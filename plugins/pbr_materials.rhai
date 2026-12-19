// Free PBR materials (panel plugin)
// Search Poly Haven and ambientCG for free materials and download one straight
// into the map's texture library: color, normal map, roughness and (for
// metals) metalness, ready for the Textures window, faces and exports.
//
// Every material on both sites is CC0 (public domain): free for any use, no
// credit needed. No account or key is needed either.

fn info() {
    #{
        name: "Free PBR materials",
        kind: "panel",
        description: "Search Poly Haven and ambientCG (CC0) and download PBR materials into the texture library.",
        hosts: ["api.polyhaven.com", "dl.polyhaven.org", "cdn.polyhaven.com",
                "ambientcg.com", "acg-download.struffelproductions.com", "acg-media.struffelproductions.com"]
    }
}

fn st(k, d) {
    let v = state_get(k);
    if type_of(v) == "()" { d } else { v }
}

// a field of a JSON object, or () when it isn't there
fn field(m, k) {
    if type_of(m) == "map" && m.contains(k) { m[k] } else { () }
}

// "red_brick_03" -> "Red Brick 03"
fn pretty(slug) {
    let out = "";
    let up = true;
    for ch in slug.to_chars() {
        if ch == '_' || ch == '-' { out += " "; up = true; }
        else if up { out += ch.to_upper(); up = false; }
        else { out += ch; }
    }
    out
}

fn search() {
    let q = st("q", "");
    q.trim();
    if q == "" { state_set("msg", "Type something to search for, e.g. brick, wood floor, rusty metal"); return; }
    let list = [];
    if st("source", "polyhaven") == "polyhaven" {
        let data = json_parse(http_get("https://api.polyhaven.com/search?t=textures&limit=24&q=" + url_encode(q)));
        let found = field(data, "results");
        if type_of(found) != "array" { state_set("msg", "Couldn't reach Poly Haven (see the Plugins log)."); return; }
        for r in found {
            let id = field(r, "slug");
            if type_of(id) != "string" { continue; }
            list.push(#{ id: id, name: pretty(id), thumb: "https://cdn.polyhaven.com/asset_img/thumbs/" + id + ".png?width=256&height=256",
                         url: "https://polyhaven.com/a/" + id, zip: "" });
        }
    } else {
        let res = st("res", "1K");
        let data = json_parse(http_get("https://ambientcg.com/api/v2/full_json?type=Material&limit=24&include=downloadData,previewData&q=" + url_encode(q)));
        let found = field(data, "foundAssets");
        if type_of(found) != "array" { state_set("msg", "Couldn't reach ambientCG (see the Plugins log)."); return; }
        for a in found {
            let id = field(a, "assetId");
            if type_of(id) != "string" { continue; }
            let zip = "";
            let folder = field(field(field(field(a, "downloadFolders"), "default"), "downloadFiletypeCategories"), "zip");
            let downloads = field(folder, "downloads");
            if type_of(downloads) == "array" {
                for d in downloads {
                    if field(d, "attribute") == res + "-JPG" { zip = field(d, "downloadLink"); }
                }
            }
            if type_of(zip) != "string" || zip == "" { continue; }
            let thumb = field(field(a, "previewImage"), "256-PNG");
            let name = field(a, "displayName");
            list.push(#{ id: id, name: if type_of(name) == "string" { name } else { id },
                         thumb: if type_of(thumb) == "string" { thumb } else { "" },
                         url: "https://ambientcg.com/view?id=" + id, zip: zip });
        }
    }
    state_set("results", list);
    state_set("msg", if list.len() == 0 { `Nothing found for "${q}"` } else { `${list.len()} materials for "${q}"` });
}

// Poly Haven: each map is its own picture: download the ones Anvil uses
fn start_polyhaven(id, name) {
    let res = st("res", "1K").to_lower();
    let files = json_parse(http_get("https://api.polyhaven.com/files/" + id));
    if type_of(files) != "map" { state_set("msg", "Couldn't get the files of " + name); return; }
    let parts = #{};
    for m in [["color", "Diffuse"], ["normal", "nor_gl"], ["roughness", "Rough"], ["metalness", "Metal"]] {
        let url = field(field(field(field(files, m[1]), res), "jpg"), "url");
        if type_of(url) == "string" && url != "" {
            parts[m[0]] = download(url, id + "_" + res + "_" + m[0] + ".jpg");
        }
    }
    if !parts.contains("color") { state_set("msg", name + " has no color picture at " + res); return; }
    add_job(#{ id: id, name: name, parts: parts, zip: -1, unzip: -1, done: false });
}

// ambientCG: one zip per material, unpacked in the background
fn start_ambientcg(id, name, zip) {
    add_job(#{ id: id, name: name, parts: #{}, zip: download(zip, id + "_" + st("res", "1K") + ".zip"), unzip: -1, done: false });
}

fn add_job(j) {
    let jobs = st("jobs", []);
    jobs.push(j);
    state_set("jobs", jobs);
    state_set("msg", "Downloading " + j.name + "…");
}

// the unpacked ambientCG pictures, by the end of their names
fn pick(files, suffix) {
    for f in files {
        let l = f.to_lower();
        if l.ends_with(suffix) { return f; }
    }
    ""
}

fn finish_zip(j) {
    let files = find_files(job_file(j.unzip), "jpg");
    let color = pick(files, "_color.jpg");
    if color == "" { state_set("msg", "Downloaded " + j.name + " but found no color picture in it"); return; }
    if import_texture(j.name, color, pick(files, "_normalgl.jpg"), pick(files, "_roughness.jpg"), pick(files, "_metalness.jpg")) {
        state_set("msg", "Added " + j.name + " to the textures");
    }
}

// the downloaded file of one Poly Haven map ("" = not downloaded)
fn part_file(parts, k) {
    if parts.contains(k) { job_file(parts[k]) } else { "" }
}

// called every frame while the window is open: finish downloads
fn poll_jobs() {
    let jobs = st("jobs", []);
    let changed = false;
    for i in 0..jobs.len() {
        let j = jobs[i];
        if j.done { continue; }
        if j.zip >= 0 {
            // ambientCG: zip -> unzip -> import
            if j.unzip >= 0 {
                let u = job_status(j.unzip);
                if u == "done" { finish_zip(j); j.done = true; }
                else if u.starts_with("error") { state_set("msg", j.name + ": " + u); j.done = true; }
            } else {
                let s = job_status(j.zip);
                if s == "done" { j.unzip = unzip_job(job_file(j.zip)); }
                else if s.starts_with("error") { state_set("msg", j.name + ": " + s); j.done = true; }
            }
        } else {
            // Poly Haven: wait for every picture
            let all = true;
            let failed = "";
            for k in j.parts.keys() {
                let s = job_status(j.parts[k]);
                if s.starts_with("error") { failed = s; }
                else if s != "done" { all = false; }
            }
            if failed != "" { state_set("msg", j.name + ": " + failed); j.done = true; }
            else if all {
                if import_texture(j.name, part_file(j.parts, "color"), part_file(j.parts, "normal"), part_file(j.parts, "roughness"), part_file(j.parts, "metalness")) {
                    state_set("msg", "Added " + j.name + " to the textures");
                }
                j.done = true;
            }
        }
        if j.done || j.unzip >= 0 { changed = true; }
        jobs[i] = j;
    }
    if changed { state_set("jobs", jobs); }
}

fn progress(j) {
    if j.zip >= 0 { return job_progress(j.zip); }
    let n = 0;
    let sum = 0.0;
    for k in j.parts.keys() { sum += job_progress(j.parts[k]); n += 1; }
    if n == 0 { 0.0 } else { sum / n }
}

fn panel() {
    poll_jobs();
    let out = [];
    let src = st("source", "polyhaven");
    let res = st("res", "1K");
    out.push(#{ t: "row", items: [
        #{ t: "button", id: "src:polyhaven", text: if src == "polyhaven" { "● Poly Haven" } else { "Poly Haven" } },
        #{ t: "button", id: "src:ambientcg", text: if src == "ambientcg" { "● ambientCG" } else { "ambientCG" } },
        #{ t: "label", text: "   Size:", small: true },
        #{ t: "button", id: "res:1K", text: if res == "1K" { "● 1K" } else { "1K" } },
        #{ t: "button", id: "res:2K", text: if res == "2K" { "● 2K" } else { "2K" } }
    ]});
    out.push(#{ t: "row", items: [
        #{ t: "input", id: "q", value: st("q", ""), hint: "search, e.g. brick, wood floor, rusty metal" },
        #{ t: "button", id: "search", text: "Search" }
    ]});
    if src == "polyhaven" {
        out.push(#{ t: "row", items: [
            #{ t: "label", text: "Powered by Poly Haven · every material is CC0 (free for any use)", small: true },
            #{ t: "link", text: "polyhaven.com", url: "https://polyhaven.com/textures" }
        ]});
    } else {
        out.push(#{ t: "row", items: [
            #{ t: "label", text: "Materials from ambientCG · every material is CC0 (free for any use)", small: true },
            #{ t: "link", text: "ambientcg.com", url: "https://ambientcg.com/list?type=Material" }
        ]});
    }
    let msg = st("msg", "");
    if msg != "" { out.push(#{ t: "label", text: msg, small: true }); }
    for j in st("jobs", []) {
        if !j.done {
            if j.unzip >= 0 {
                out.push(#{ t: "label", text: "Unpacking " + j.name + "…", small: true });
            } else {
                out.push(#{ t: "row", items: [
                    #{ t: "label", text: "Downloading " + j.name, small: true },
                    #{ t: "progress", value: progress(j) }
                ] });
            }
        }
    }
    out.push(#{ t: "separator" });
    for r in st("results", []) {
        let row = [];
        if r.thumb != "" { row.push(#{ t: "image", url: r.thumb, w: 72.0, h: 72.0 }); }
        row.push(#{ t: "label", text: r.name });
        row.push(#{ t: "button", id: "dl:" + r.id, text: "Download" });
        row.push(#{ t: "link", text: "page", url: r.url });
        out.push(#{ t: "row", items: row });
    }
    out
}

fn panel_event(id, value) {
    if id == "q" { state_set("q", value); }
    else if id == "search" { search(); }
    else if id.starts_with("src:") {
        state_set("source", id.sub_string(4));
        state_set("results", []);
        if st("q", "") != "" { search(); }
    }
    else if id.starts_with("res:") {
        state_set("res", id.sub_string(4));
        // ambientCG's download links depend on the size
        if st("source", "polyhaven") == "ambientcg" && st("q", "") != "" { search(); }
    }
    else if id.starts_with("dl:") {
        let mid = id.sub_string(3);
        for j in st("jobs", []) {
            if !j.done && j.id == mid { state_set("msg", j.name + " is already downloading"); return; }
        }
        for r in st("results", []) {
            if r.id == mid {
                if r.zip != "" { start_ambientcg(r.id, r.name, r.zip); } else { start_polyhaven(r.id, r.name); }
                return;
            }
        }
    }
}
