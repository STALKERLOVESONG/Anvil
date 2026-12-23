<p align="center">
  <img src="assets/anvil_logo.png" width="128" alt="Anvil logo">
</p>

<h1 align="center">Anvil</h1>

<p align="center">
  A Hammer-style level editor written entirely in Rust, for <b>Roblox</b>, <b>Unity</b> and <b>Blender</b>.
  <br>
  <a href="https://github.com/STALKERLOVESONG/Anvil/releases/latest">Download</a> ·
  <a href="#features">Features</a> ·
  <a href="#building-from-source">Build from source</a> ·
  <a href="CHANGELOG.md">Changelog</a>
</p>

<p align="center">
  <a href="https://github.com/STALKERLOVESONG/Anvil/actions/workflows/ci.yml"><img src="https://github.com/STALKERLOVESONG/Anvil/actions/workflows/ci.yml/badge.svg" alt="CI"></a>
</p>

<p align="center">
  <img src="docs/images/lighting.png" width="720" alt="Anvil's 3D view: sun shadows, a warm point light and ambient occlusion">
</p>

Block out maps with brushes, whole buildings, stairs, editable meshes, props and decals in
four viewports. Playtest them at Roblox scale, edit together with friends, extend the
editor with plugins, and export to Roblox (files, or uploaded through Open Cloud), Unity or
Blender.

## Features

- **Building:**
  - Brushes, walls, and whole buildings from an outline (with floor, ceiling
    and trim).
  - Doors and windows as real boolean holes, on walls and meshes.
  - Stairs with railings, a knife, mesh union / subtract / intersect, 3D text from any
    installed font.
- **Editing:**
  - Move / rotate / scale gizmo with plane handles and Local / Global axes.
  - Vertex and face editing, and a UV editor.
  - Per-face textures with tint, collisions that stop parts flush, Shift-constrain, and a
    randomize scatter.
- **Looks:** a software renderer with sun shadows, point lights, ambient occlusion, sky,
  fog and mipmapped textures. Five UI themes.
- **Content:**
  - OBJ / STL / glTF models with thumbnails.
  - Half-Life / Source content (VPK, GMA, MDL, VTF), a Sketchfab browser plugin, and a
    free PBR materials plugin (Poly Haven / ambientCG, CC0).
- **Roblox:**
  - `.rbxmx` and command-bar Luau export, and Open Cloud upload.
  - MaterialVariants with normal / roughness / metalness maps.
  - ProximityPrompts and working teleports, plus live sync into Studio.
- **Unity and Blender:**
  - Unity: `.obj` + `.mtl` export, plus an entity script.
  - Blender: a textured `.glb` or a real `.blend` (folders become collections), plus live
    sync into Blender.
- **Together:**
  - Team Create over your LAN or a VPN, with live edits, floating cameras and colored
    selections.
  - One room code to join (no IP addresses to type), host approval, and one-click Rejoin
    if a connection drops.
- **Safe by default:**
  - Plugins have to be approved, and their web and file access is fenced in.
  - Your Roblox key is encrypted for your Windows account.
  - Packages have size caps against zip bombs.
  - Updates are checked against their published SHA-256.
  - Saves are all-or-nothing (a crash mid-save keeps your last good map), and saving over
    a map keeps the previous version as `.bak`.

## Getting it

Grab `Anvil-x.y.z.zip` from the [latest release](https://github.com/STALKERLOVESONG/Anvil/releases/latest),
unzip it anywhere and run `anvil.exe` (Windows 10/11). Anvil tells you when a new version is
out and can update itself.

## The window at a glance

- **Menu bar:** File, Edit, Team, View, plus Content, Textures, Plugins, Export, Settings
  and Help windows.
- **Toolbar:**
  - **▶ Playtest** (F5).
  - Collisions, and Move / Rotate / Scale (Ctrl+2 / Ctrl+4 / Ctrl+3) with Local / Global (Ctrl+L).
  - The grid (− / +, or `[` `]`) with Snap, and the work plane height.
  - **4 views / 1 view.** Ctrl+Space maximizes the view under the mouse.
- **Left panel:**
  - Tools, grouped into Edit, Build, Place and Gameplay, with their keys. Hover one for a
    hint.
  - The current tool's settings.
  - Your model library and the map's textures, as collapsible sections.
- **Views:**
  - 3D, Top, Front and Side.
  - Double-click a view's title strip to maximize it.
  - In the 3D view, WASD / Q E fly and right drag looks around (see [Controls](#controls)).
- **Right panel:**
  - The **Inspector** on top, and the **Objects** list below. Drag the line between them to
    resize.
  - The Objects list has search (by name or type), folders you can collapse, and
    right-click menus: focus, hide, delete; rename, ungroup.
  - Double-click an object to focus it. Whatever you select in a view is revealed in the
    list.
- **Status bar:** messages on the left, then the cursor position, grid, work plane and
  selection count.

Five themes (Dark, Light, Hammer grey, Midnight blue, High contrast) and an accent color
are under View → Theme.

## Building from source

You need [Rust](https://rustup.rs) (stable) on Windows.

```
cargo run --release
```

**`build.bat`** makes a small, optimized `anvil.exe` (no console, no debug info). It puts it
with the plugins and README in a `dist\Anvil` folder next to the build output, plus a zip
and its SHA-256, ready to share. Tagged pushes (`v1.2.3`) build the same thing on GitHub
Actions and publish it as a release.

You can also pass a map: `anvil.exe mymap.anvil`.

Before sending a change: `cargo fmt --all -- --check` (the style is in `rustfmt.toml`) and
`cargo test --release`. CI runs both, plus a `--locked` build, on every push.

The exe, window and taskbar use the anvil badge (`assets/anvil_logo.png` /
`assets/anvil.ico`). The "ANVIL" title in the menu bar is OCR A Extended italic, which is
loaded from Windows' fonts at startup and isn't shipped, because it's a licensed font. On
PCs without it, the title uses the normal font. Click the logo for About.

## Controls

Anvil's keys follow **Roblox Studio** by default. **Settings > Controls & shortcuts** switches to
the **Classic Anvil** preset (the keys from 1.2 and earlier) and lets you change any key: click
it, then press the new key. Conflicts are flagged there. **F1** shows every key of the preset
you're using.

| | Roblox Studio (default) | Classic Anvil |
|---|---|---|
| Fly the 3D camera | WASD / Q E with the mouse over the view (Shift = slower) | Hold right mouse + WASD / Q E (Shift = faster) |
| Look / pan | Right drag / middle drag | Right drag / middle drag |
| Scroll | Zoom toward the cursor | Dolly straight ahead |
| Orbit the focused selection | `,` / `.` (F focuses first) | `,` / `.` while holding right mouse |
| Select tool / Move / Scale / Rotate | Ctrl+1 / Ctrl+2 / Ctrl+3 / Ctrl+4 | 1 / W / R / E |
| Local / global axes | Ctrl+L | X |
| Group / ungroup | Ctrl+G / Ctrl+U | Ctrl+G / Ctrl+Shift+G |
| Union / subtract / intersect | Ctrl+Shift+G / Ctrl+Shift+N / Ctrl+Shift+I | — / Ctrl+Shift+N / Ctrl+Shift+I |
| Turn 90° / tilt 90° | Ctrl+R / Ctrl+T | Ctrl+R / Ctrl+T |
| Anchor / unanchor | Alt+A | Alt+A |
| UV editor | Alt+U | Ctrl+U |
| Objects list | Ctrl+click adds one, Shift+click a range | Shift+click adds one, Ctrl+click a range |

Both presets share the rest: 1-0 pick tools, Tab mesh edit, F focus, H / Shift+H / U hide,
Ctrl+D duplicate, Ctrl+Z / Ctrl+Y undo / redo, `[` `]` grid, F5 playtest, Ctrl+Space
maximize a view.

## Tools (keys 1-0)

| Key | Tool | What it does |
|---|---|---|
| 1 | Select | Click to select. Shift or Ctrl+click adds. Drag to move, drag the handles to resize (Shift = even on all axes), Shift+drag clones. |
| 2 | Block | Drag a rectangle to draw a brush (Shift = perfect square) |
| 3 | Wall | Drag a line in the Top or 3D view. It stays straight (every 45°); hold Ctrl for any angle. |
| 4 | **Building** | **Drag a box** for a rectangular building (add Alt for a square), or click the corners of a closed loop: each line stays straight (every 45°, Ctrl = any angle). Click the first point, double-click or press Enter to close it. This builds walls (corners overlap cleanly) plus an optional floor and ceiling that sit flush with the outside of the walls, all in a new folder. |
| 5 | **Polygon** | Same loop. Once it's closed, move the mouse to set the height live (snaps; Ctrl = free), then click to build one extruded mesh you can edit. Esc cancels. |
| 6 | **Door** | Click a wall to cut a door-shaped boolean hole (works on meshes and odd-shaped brushes too: the opening lines up with the face you click). On a floor it cuts a hatch. Hovering shows where it'll go; hold the mouse down to see it clearly and slide it, then let go to cut. Ctrl = no snapping. |
| 7 | **Window** | Same as Door, for a window hole with an optional glass pane (the preview shows both) |
| - | **Trim** | Click a wall to run a trim strip along it at that height: near the bottom for a baseboard, the top for a crown, anywhere between for a stripe. On a building it wraps the whole way around, outside or inside (whichever face you click), with clean corners. Doors and windows cut through it. Height, depth and color are in the tool panel. |
| 8 | Prop | Place a library model (.obj / .stl / .glb / .gltf). A see-through ghost shows where it'll land, in every view. Lights and spawns get a ghost too. |
| 9 | **Decal** | Click a wall or floor to stick a textured plane on it (dirt, posters, papers) |
| 0 | Light | Point light |
| - | Spawn | Flat spawn pad (playtest starts here). Visible in the editor, invisible in the exported game. |
| - | **Stairs** | Click the bottom, then the top (a floor above, the top of a wall). Builds steps, side trim and handrails in a Stairs folder. Width, step height and rails are set in the tool panel. Steps and posts can be swapped for your own prefab: select it, then click *Use selection*. |
| - | **Prompt** | A Roblox ProximityPrompt ("Press E to …"). The Inspector edits its action/object text, key, gamepad button, hold time, range, line of sight, style and UI offset. |
| - | **Teleport** | Click the pad, then where it sends players. Touch pads or prompt teleports, with cooldown and exit offset; *Two-way* makes a pad back. Exports to Roblox with a working Script. |
| - | **Knife** | Drag a line across walls or meshes. **Split** cuts them into two objects, **Slice** just adds an edge. Cuts the selection, or everything under the line. |
| - | Plugin tools | Any tool plugin, e.g. **Align Sizes** |

**Boolean carve** (Ctrl+Shift+C): every selected box cuts a hole in the box brushes it
overlaps, and then the cutters are removed. Openings are kept as editable holes on the
brush, listed in the Inspector, where you can tweak or remove them.

## Move / rotate / scale

- **Toolbar:** the top bar has **Move (Ctrl+2)**, **Rotate (Ctrl+4)**, **Scale (Ctrl+3)** and **Global/Local (Ctrl+L)** (Classic preset: W / E / R / X). Local uses the object's own axes for moving, rotating and scaling.
- **Objects:** the handles come from the Transform Gizmo plugin.
- **Mesh edit mode:** the same handles appear on the selected vertices or faces.
- **Snapping:** handles snap to the grid, and rotation snaps to 15°. Hold **Ctrl** to drag freely.

## Collisions and plane handles

- **Collisions** (the ⛶ button in the top bar, or the Select tool's settings): works like
  Roblox Studio's Collisions toggle.
  - **Moving:** dragging, the gizmo and arrow keys stop a part flush against whatever it
    would push into. It still slides along walls and floors, and it won't jump through
    thin walls.
  - **Rotating:** the gizmo ring and *Rotate 90°* stop at the angle where the part
    touches something.
  - **What counts:** real shapes are tested, not boxes. Parts with *Collide* off are
    ignored.
  - **Off** (the default) moves freely, like before.
- **Plane handles:** in Move mode the gizmo has three small colored squares between the
  arrows. Drag one to move only in that plane (for example along the floor without
  changing height).
  - Works in Local and Global mode and snaps to the grid (Ctrl = free).
  - Also on the vertex/face gizmo in mesh edit mode.

## 3D view buttons

The 3D view's header has **Persp / Top / Bottom / Front / Back / Left / Right**. All but Persp are flat (orthographic) views inside the 3D view:

- Right- or middle-drag to pan.
- Scroll to zoom toward the cursor.
- **Persp** returns to where your camera was.

## Textures per face, tint and settings

- **Inspector → Texture settings:**
  - tile size ×, offset, rotation, and **tint** (a color multiplied into the texture, like Roblox Texture.Color3)
  - Roblox textures can't rotate, so rotation shows in the preview and Unity only.
- **Faces tool:**
  - Click faces of walls, floors or meshes (Shift/Ctrl+click adds), then give just those faces their own texture and settings.
  - Mesh edit face mode (Tab, then 2) has the same panel.
- **Exports:**
  - Roblox gets one `Texture` per face, with `Color3` set to the tint.
  - Unity gets one material per texture.

## Wall trim

With the **Wall** tool, tick *Add trim to new walls* in its settings. Pick Baseboard
and/or Crown, plus their height, depth and color (shared with the Trim tool).

- Each wall you draw gets the strips on both sides.
- Where walls meet, the strips run on so the corners close.
- Doors and windows cut through them.
- The strips are ordinary boxes named `Trim <wall> …`, so you can edit or delete them.

## Tool settings, trim and themes

- **Tool settings:** the box under the tool list shows the active tool's options.
  - **Wall / Building:** height, thickness, colors and materials, floor and ceiling,
    **trim**, and textures for new walls and floors.
  - **Door / Window:** sizes, sill and glass.
  - **Other tools:** light range and brightness, spawn and decal size, polygon height,
    knife mode, text, and stairs.
- **Building trim:** tick *Baseboard* and/or *Crown* and the Building tool adds strips
  along the inside of the walls, with clean corners. For trim anywhere else (outside,
  mid-wall, on a single wall), use the **Trim** tool. Doors and windows cut through any
  trim they overlap.
- **Themes:** View → Theme (or Settings > Look) offers Dark, Light, Hammer grey, Midnight
  blue and High contrast, plus an accent color.

## Mesh booleans

The **Union**, **Subtract** and **Intersect** buttons at the right end of the top toolbar, or
Edit → Boolean (the first object you selected is the one that changes):

- **Union** merges the other selected shapes into it.
- **Subtract** cuts them out of it.
- **Intersect** keeps only the overlap.

Works on any brush shape, editable meshes and props. A typical use: drop a cube or a
sphere where you want it, select the model and then the shape, and pick Subtract. The
result is an editable mesh (Tab).

## Sketchfab (plugin)

- **Which file it downloads:** Sketchfab offers each model as a .glb and as a zipped .gltf.
  The plugin takes whichever is smaller.
- **While downloading:** you see progress and a *Cancel* button. Dropped connections are
  retried twice.
- **After downloading:** unpacking, parsing and texture decoding happen in the background,
  so the editor doesn't freeze.
- **Materials:** both glTF kinds load, metal/roughness and the older
  specular/glossiness that many Sketchfab models use. A material with only a color shows
  that color instead of white.

Plugins → **Sketchfab** → *Open window*.

1. Search for downloadable models. Results show pictures, authors and licenses.
2. **Download** puts one straight into the model library (glTF with textures).
3. Downloading needs your own Sketchfab API token (sketchfab.com → Settings → Password &
   API). It's saved encrypted for your Windows account.
4. Check each model's license on its page before you use it.

## Free PBR materials (plugin)

Plugins → **Free PBR materials** → *Open window*. Search **Poly Haven** or **ambientCG**
(pick the site and a 1K or 2K size at the top), then click **Download** on a material.

- The material lands in the map's **Textures** window with its color, normal and roughness
  pictures (and metalness for metals), selected and ready to drag onto walls or Apply.
- Every material on both sites is **CC0**: free for any use, no credit needed. No account
  or key either.
- Poly Haven pictures download one by one. ambientCG's come as a zip, unpacked in the
  background. The files stay in the plugin's folder.
- One undo step removes the material again.

Plugins can add a downloaded material with `import_texture(name, color, normal,
roughness, metalness)`: paths of pictures in the plugin's folder, `""` for a missing map.

Plugins of the new **panel** kind can have their own windows, and can reach the websites
they list (HTTPS only, shown before you allow the plugin). They can only download, unzip
and import inside their own folder.

## PBR maps

Textures can also have a **roughness** and a **metalness** map (Textures window).

- Open Cloud uploads them with the rest.
- Roblox exports put them on the texture's MaterialVariant (`RoughnessMap` /
  `MetalnessMap`).

## Blender export

Export → Unity / Blender tab → **Blender file (.blend)…** or **Scene (.glb)…**

- **The scene:** one Blender object per Anvil object, with textures embedded, colors,
  transparency and point lights. Units follow *Meters per unit*.
- **The .blend:** if Blender is installed (found automatically, including the Steam
  version, or set `blender.exe` yourself), Anvil runs it in the background to save a real
  `.blend` where your folders become collections.
- **Without Blender:** the `.glb` opens with File → Import → glTF 2.0.

## Updates and security

- **Updates:**
  - Anvil checks this repository's latest release when it starts (turn that off in
    **About**, click the logo).
  - Anvil checks the latest release when it starts (you can turn that off).
  - If there's a newer one, a banner offers **Update**:
    - It downloads only from GitHub over HTTPS.
    - It refuses releases without a published SHA-256, and checks the download against it.
    - It keeps the old version as `anvil.old.exe`.
- **Roblox API key:** saved encrypted with Windows (DPAPI), so only your Windows account
  can read it. An older plain-text key is converted automatically.
- **Plugins:**
  - A new or changed plugin script doesn't run until you click **Allow** (you see its
    code first).
  - The bundled plugins are always allowed.
  - Plugins can't run programs. They can only reach the websites they list (HTTPS), and
    only read and write files inside their own folder.
- **Packages:**
  - Opening an `.anvilpak` can't write outside its folder.
  - It's capped at 20,000 files, 512 MB per file and 3 GB in total, which stops "zip
    bombs".

## Live sync to Roblox Studio and Blender (experimental)

Settings → *Experimental: live sync*. Tick **Live sync on**, then:

- **Roblox Studio:** click *Install Roblox Studio plugin* and restart Studio.
  1. Click **Plugins → Live sync**. Studio asks once whether the plugin may talk to
     127.0.0.1; allow it.
  2. The map appears in `workspace.AnvilLive` and follows your edits.
- **Blender:** click *Save Blender add-on…*.
  1. In Blender: Edit → Preferences → Add-ons → Install…, pick the file, and tick it.
  2. In the 3D view sidebar (N), open **Anvil → Start live sync**.
  3. The map appears in an "Anvil Live" collection.
- **Updates:** only changed objects are sent, a few times a second. It's one-way (Anvil →
  Studio / Blender).

**Safety:**
- The server listens on 127.0.0.1 only and is read-only.
- Every request needs the secret token built into the plugin and add-on. *New token*
  makes old copies stop working.
- It refuses requests whose Host isn't localhost, so a web page can't reach it through
  DNS tricks.
- It never adds CORS headers, so websites can't read the data.

## 3D lighting (View → 3D lighting)

The 3D view is lit like a real scene. Pick a quality to match your PC:

| Quality | What you get |
|---|---|
| Off | The old flat shading (fastest) |
| Low | Sky light, a sky gradient, distance fog, and **Light objects actually light things** (in their color, fading with range) |
| Medium (default) | + **sun shadows** |
| High | + soft shadow edges and **ambient occlusion** (darker creases where walls meet floors) |
| Ultra | + sharper shadows that reach further, and stronger AO |

- **Settings:** set the sun's direction (compass angle and height), the sky and the fog
  distance in Settings > Viewports.
- **Speed:** shadows are only redrawn when something moves.
- **What it affects:** only the preview. Exports are unchanged.

### Enhanced preview: baked lighting and post-processing

Click **Enhanced: Off** at the right of the 3D view's title strip to turn it on (also in
View → 3D lighting). Anvil's own playtest uses it too, even with the preview off (Settings >
Viewports > "Always in Anvil's playtest"), so what you preview is what you play.

- **Baked lighting.** The light that doesn't move is worked out once by tracing rays through
  the whole map, then reused every frame:
  - sun shadows everywhere, not only near the camera,
  - shadows from Light objects (in the normal view their light goes through walls),
  - ambient occlusion in corners and under things,
  - one bounce of light: a sunlit floor or wall brightens what's next to it, in its color.
- **Post-processing:** edge smoothing, bloom around bright light and sky, soft highlights,
  and color grading (exposure, contrast, saturation, warmth, vignette). Settings > Viewports
  has a slider for each, and Reset effects.
- **When it bakes.** In the background, when you turn it on and after you change the map
  (once edits stop for a moment). The title strip shows "baking light 40%". Until it's done,
  the normal lighting stands in, and objects you just changed use it.
- **Bake quality** (Settings > Viewports): Fast (about every 2 studs, hard sun shadows),
  Normal (every stud, soft shadows) or High (every half stud). Big maps use coarser detail
  so a bake stays quick. Measured on an 8-core laptop:

  | Map | Fast | Normal | High |
  |---|---|---|---|
  | 3,000 blocks with 30 lights | 1.3 s | 2.7 s | 6.6 s |
  | A Source map (gm_low_budget_abandoned_town) | 2.0 s | 4.5 s | 10.8 s |

- **Speed while you work.** Drawing with a finished bake is about as fast as the normal
  view on High, since there's no shadow map or screen-space AO to redo. Bloom and the
  vignette are drawn by the graphics card. In one big 3D view (as in the playtest) frames took 70 ms against
  78 ms for the normal view on High on the 3,000-block map, and 45 against 55 ms on the
  Source map. Edge smoothing is the costliest effect; turn it off for a few more frames.
- **Not baked:** see-through and cut-out pictures (fences, leaves) cast solid shadows, as in
  the normal view. Plugin playtests (like an external game) and exports don't get the effects.

## Hiding, right-click menu, drag-and-drop textures, randomize

- **Hiding:**
  - **H** hides the selection, **Shift+H** hides everything else (isolate), and **U**
    shows everything again.
  - The Inspector has **Hide / Isolate / Unhide all** buttons, and every row in the
    Objects list has an eye icon.
- **Right-click** an object in any view for Hide, Hide everything else, Unhide all,
  Focus, Duplicate, Apply active texture and Delete.
- **Drag a texture** (its picture in the Library list or the Textures window) onto an
  object in any view to apply it. Hold **Alt** while dropping to put it on just that one
  face.
- **Edit → Randomize offset / rotation…:** small random nudges, only on the axes you tick
  (for example X/Z offset plus Y rotation), so clutter looks placed by hand.
  - **Re-roll** tries again from where things were before, in the same undo step.
  - Set a seed for the same result each time.

## UV editor (Alt+U)

Edit → UV editor, or *Open UV editor* under a texture's settings.

- **What it edits:** the selected objects, or the selected faces when you're using the
  Faces tool.
- **The canvas** shows the texture tiling behind the face's real UV outline:
  - **Drag inside** to slide the texture.
  - **Drag a corner** to scale it (Shift keeps it even).
  - **Drag the ring** to turn it.
  - **Scroll** to zoom.
  - **Snapping:** moves snap to 1/8 tile, scale to 1/8 steps, rotation to 15°. Hold
    **Ctrl** to drag freely.
- **Buttons:**
  - **Fit to face** stretches the texture exactly once across the face. For a whole
    object it uses the biggest face.
  - **Rotate 90°**, **Reset**, plus the number fields.
- **In the 3D view** (while the UV editor is open): **Alt+drag** a face to slide its
  texture with the mouse, and **Alt+Shift+drag** to turn it.

## Thumbnails

- **Model library:** shows a rendered picture of every model (textured). Click a picture
  to pick that prop.
- **Textures list:** shows small swatches.
- **Half-Life browser:** shows a preview of the selected prop straight from the game
  files, without importing it.
- **Caching:** pictures are kept in a `thumbs` folder next to anvil.exe and redrawn when
  the model file changes.

## 3D text

- **Placing:** pick the **Text** tool, type, search your installed fonts, set height and depth. Click a wall to lay it flat on the wall, or the floor to stand it up facing you.
- **Sharing:** it's saved as a mesh, so people without the font still see it.
- **Editing:** the Inspector edits and rebuilds it.

## Team Create (Team menu)

Edit one map together, live, like Roblox Team Create.

- **Host:** Team → Team Create… → *Create room*. You get a **room code** (like
  `ABCD-EF23`, with a Copy button). Send it to your friends. When someone asks to join,
  you click **Allow** or **Deny**.
- **Join:** type the room code under *Join a room* and press *Join*. Anvil finds the room
  and connects. Your open map is replaced with the room's map, so save it first if you
  want to keep it.
- **Where room codes work:** on the same home network, or the same VPN: Tailscale,
  ZeroTier, Radmin VPN or Hamachi. Anvil has no server of its own, so a code can't
  find a PC across the plain internet. For that, open *Advanced*: the host's address
  (with a forwarded port and *Let people from the internet in*), plus the room code as
  the password.
- **While you work:**
  - Everyone's edits sync about 10 times a second.
  - Other people float in the views as colored balls with their name and tool.
  - Whatever they have selected is outlined in their color.
  - Undo only undoes your own changes.
- **Importing maps in a room:** host or guest can use *File → Import Source map* while
  connected. Everyone gets the brushes, props, lights, spawns, folders and textures, and
  can edit them.
- **Textures and models:** the files the map uses are copied over automatically, including
  each prop's `.mtl` and texture images (or a glTF / Sketchfab model's `.bin` and textures). So props (Half-Life imports too) show up textured
  for everyone, even if only one of you has the game.

**Safety**
- **Your IP address:**
  - Guests only ever connect to the host, so guests never see each other's IP addresses.
  - The host only accepts people on the same network or VPN (Tailscale / ZeroTier `100.x`
    addresses work) unless you tick *Allow joins from the internet*.
  - With internet joins on, people who connect can see your IP address. Using a VPN mesh
    is safer and keeps real IPs private.
- **Who can get in:** every join needs the room code *and* your approval. Wrong codes
  are slowed down and blocked after 5 tries. Both sides must run the same Anvil version.
- **Finding a room** never sends the code itself. The joiner asks with a random number
  and a tag made from the code, and only a host with that code answers. Hosts answer only
  LAN / VPN addresses, rate-limited.
- **What peers can send:** only plain data, never code.
  - Everything received is checked first: sizes, numbers and mesh indices. Anyone who
    sends broken data is removed.
  - Messages and connections have size and rate limits.
- **Files:**
  - Only files the map uses *and* that were added on your own PC are ever sent. A peer
    can't ask for anything else, even by adding a path to the map.
  - Downloaded files go into a `team_files` sandbox folder with cleaned-up names.
- **Network paths:** Anvil never opens `\\server\share` paths from a map, so a map
  can't make Windows hand your login hash to someone else's server.

## Terrain

Tools → **Terrain** (in *Place*). **New terrain** makes a flat ground in front of the camera
(64 × 64 squares of 4 studs by default; set both before clicking). **Add hills** throws
rolling hills on the selected one.

- **Sculpt:** hold the left button on the terrain in the 3D view. **Raise**, **Lower**,
  **Smooth** or **Flatten** (to the height where the stroke started). Shift swaps raise and
  lower. Radius and strength are below the buttons; a ring shows the brush.
- **Paint:** give the terrain up to four texture **layers** (tool panel or Inspector), then
  pick *Layer 1-4* and paint. Layers blend smoothly into each other, per pixel in the 3D
  view. Free materials from the *Free PBR materials* plugin work well here.
- Each stroke is one undo step.
- **Edit as mesh (Tab)** turns a terrain into a normal editable mesh. Each square keeps its
  main texture, and the blending is gone.
- **Exports** get the terrain as a mesh, each triangle with the layer that shows most
  there. Roblox gets it as wedge parts like any mesh (big terrains make many parts).

## Smooth shading

Every object has a **Shading** setting in the Inspector:

- **Flat:** every face shaded on its own (low-poly look).
- **Auto** (the default, 60°): faces that meet at less than the angle are shaded as one
  smooth surface, and sharper edges stay crisp. So spheres, cylinders and imported models
  look round, and boxes stay sharp. **An imported model that comes with its own normals
  (glTF, FBX, OBJ) keeps them** at 60°, hard edges and all. Flat, Smooth or another angle
  replaces them.
- **Smooth:** the whole object is shaded as one smooth surface.

The 3D view, lighting bake and the Unity, Blender and Footlong exports all use the same
normals. It applies to the whole selection at once.

## Models in separate parts

Add a model file with several objects in it (`.fbx`, `.glb`/`.gltf`, `.obj`) with **Add model**,
by dropping it on the window, or with **Import model in parts** in the Gun or Item Maker. The
**Import model** window lists what's inside: untick what you don't need, or pick **As one piece**.
The parts arrive in one folder, each with its own name, place and pivot. In the Makers each part
also gets a suggested role from its name; check them there.

A model that is one mesh can be cut **into loose pieces** or **by material**, on import or later
(right-click the model > Split model).

## Hand poses (Gun, Item and Wearable Maker)

Select a grip point and press **Edit fingers on the hand**. Drag the dots: a fingertip bends the
whole finger, a joint bends up to there. **Move hand** and **Turn hand** place the hand, and
**Wrap fingers** closes every finger until it touches your model. Name the pose and **Save** it to
find it under **My poses** for any other gun, or use **Copy pose** and **Paste pose**. The game's
own poses are never changed. The hand shows once Anvil has read your game files (Game reference).

**Hold anywhere along the handguard** (on the Support grip) lets the hand take a handguard anywhere
between its two ends and slide along it, instead of in one place. Anvil measures the handguard; move
the two points (G2 and G2+) to change where it starts and stops. Leave it off for pumps.

A finished pack that has more in it than your map (stocks, mounts) can still get your hands:
**Hands into a finished pack…** changes the grips and nothing else. `anvil --grab-lines in.mustard
out.mustard` adds only the handguard line to one.

## Mesh editing (Tab)

Select a mesh and press Tab. Brushes, **models (props)** and **decals** are converted to an
editable mesh first; models and decals keep their textures exactly (each face gets the
model's picture and UVs), and Ctrl+Z undoes the conversion. The Faces tool and the Knife
take models and decals too.

- **1**: vertex mode. **2**: face mode.
- Click or marquee to select, drag to move (snaps to the grid). Use the Front and Side views to move things vertically.
- **Ctrl+E** extrudes the selected faces, **M** merges vertices, **N** flips faces, **Del** deletes. You can type a single vertex's exact position in the panel.
- **Inset** (face mode) shrinks each selected face by the amount next to the button, with a
  ring of faces around it, ready to extrude into a panel, window or button.
- **Loop cut** (edge mode, one edge selected) cuts a new edge loop through the middle of the
  strip of four-sided faces across that edge.
- **Subdivide** splits every face into quads (same shape, more to edit); **Smooth
  subdivide** also rounds the mesh off (Catmull-Clark), e.g. a box into a pebble.
- Per-face textures stay on their faces through all of these.

## Folders

Shift+click several objects, then press **Ctrl+G** (or click Group) to put them in a folder.
Folders nest. In the Objects list you can:
- collapse a folder (the arrow),
- hide or show everything in it (the eye),
- click its name to select everything in it,
- right-click it to rename, hide or ungroup it.

Folders export as Models in Roblox and as name prefixes in Unity.

The list only draws the rows on screen, so it stays fast with thousands of objects. Search
filters by name or type.

## Playtest (F5)

A first-person character at Roblox scale: 2×5 studs, 16 studs/s walk, 50 studs/s jump and
Roblox gravity. It collides with every part that has CanCollide on. Controls: WASD, mouse look,
Space to jump, Shift to run, Esc to stop. You start on the first Spawn, or under the camera if
there isn't one.

It uses the [enhanced preview](#enhanced-preview-baked-lighting-and-post-processing)'s
baked lighting and post-processing unless you turn that off in Settings > Viewports.

## Transparency

- **Textures** (walls, meshes, imported maps): select the object, then set *Texture
  transparency* in the Inspector, or use the Textures window. This changes the texture
  everywhere it's used.
- **Props:** select one, then set *Transparency* in the Inspector. This changes the model
  file, so every copy changes.

Modes:
- **Solid.**
- **Cut out:** see-through pixels are holes. For leaves, fences and grates.
- **See-through:** blended. For glass.

Half-Life materials bring their own setting (`$alphatest`, `$translucent`). A picture
with alpha but no such setting stays solid.

## Textures & decals

**Textures** window → *Add texture…* and pick an image. Each texture has:

- a normal map (optional)
- a **Metallic** flag and a base material
- **scale** (units per tile) and **offset** (units)
- Roblox image and normal ids, filled in automatically by an upload

Use *Apply to selection* to texture parts, or *Use for decals* to pick the decal image. The 3D
view previews textures, normal maps, metal sheen and decal transparency.

## Plugins

Plugins are [Rhai](https://rhai.rs) scripts in the `plugins` folder next to `anvil.exe`.
Use **Plugins → New plugin…** to start from a template that lists the whole API. There are
three kinds:

- `command`: runs once from the Plugins window
- `tool`: receives viewport clicks, with the hit object, point, normal and nearest edge
- `move`: adjusts the drag while the selection is being moved
- `gizmo`: draws handles on the selection in every viewport and owns drags that start on them (`draw`, `pointer_down`, `pointer_drag`, `pointer_up`, `on_key`)

Bundled plugins:

- **Transform Gizmo** (gizmo, on by default): Unity-style handles on the selection with the Select tool.
  - **W** move: drag an arrow to slide along that axis, or the center square to move freely.
  - **E** rotate: drag a ring. It snaps to 15°.
  - **R** scale: drag a cube to stretch along that axis, or the center cube to scale everything.
  - **X** switches between global and local axes.
  - Hold **Ctrl** to turn snapping off. It works in all four views and with several objects selected (it pivots on the selection's center).
  - Because it's a script (`plugins/transform_gizmo.rhai`), you can change handle size, colors or snapping and press Reload; no recompiling.

- **Align Sizes** (tool): click an edge on the part to stretch, then an edge on the target. The first part grows or shrinks along its own axis until the edges line up, and its opposite side stays put.
- **Snap To Part** (move, on by default): while you drag, the selection snaps flush against nearby parts and is pushed back out instead of overlapping them.
- **Random Colors** (command): a small example.

Each plugin run is one undo step. Scripts are limited to 5M operations, so a runaway loop can't hang the editor.

**Playtest plugins.** A plugin with `fn playtest()` takes over **F5** (Shift+F5 and the
*Anvil's own* button still start the built-in playtest). To hand the map to an outside
game it can write it into its own folder:

- `export_scene(name, meters_per_unit)`: the whole map, textured (glTF, PNG pictures).
- `export_boxes(name, meters_per_unit, props)`: what a player collides with, as upright
  boxes. Walls keep their door and window holes, ramps become steps, and the first
  spawn pad is the node `start anvil`.

**Programs (only with `programs: true` in `info()`).** Such a plugin can:

- `pick_folder(title)`: ask you to pick a folder in a normal folder dialog.
- `granted_folders()`: list the folders you picked for it.
- `exists(path)`: check whether a file exists inside those folders.
- `run_program(exe, args, env, cwd)`: start an `.exe` from inside those folders.
  - It can't start scripts, files it downloaded into its own folder, or programs on
    network shares.
  - It can't change `PATH`-like variables.
  - The first time it wants a program, Anvil asks you with a Yes / No box.

## Building with an AI assistant (MCP)

`anvil.exe --mcp` runs Anvil as a [Model Context Protocol](https://modelcontextprotocol.io)
server, so an assistant like Claude can build maps for you.

**What it can do:**
- Make, open and save maps.
- Lay out buildings from an outline, and cut doors and windows.
- Add gable, hip or flat roofs.
- Place boxes, ramps, stairs, props, lights and spawns.
- Search your mounted Half-Life / GMod content, and import its textures and models.
- Render a view to check its work.

**Add it to Claude Code** in `~/.claude.json` (it shows up in new sessions):

```json
"mcpServers": {
  "anvil": { "type": "stdio", "command": "C:\\path\\to\\anvil.exe", "args": ["--mcp"] }
}
```

It edits a map file; open that file in Anvil to see and keep working on it.

## Saving & sharing

- **Save** (Ctrl+S) writes an `.anvil` map. It's JSON, and it points at your texture and model files where they are on your PC.
  - Saving is all or nothing: the map is written to a temporary file and swapped in, so a crash, a full disk or a power cut mid-save leaves the last good map. Saving over a map keeps the version it replaces as `<name>.anvil.bak`.
- **File → Save package for sharing (.anvilpak)** writes one file holding the map plus every texture, normal map and prop it uses, including each prop's `.mtl` and its textures. Uploaded Roblox ids come along too.
  - Send that file to anyone. **File → Open** on an `.anvilpak` unpacks it into `packages/<name>/` next to `anvil.exe` and loads the map with all paths fixed.
- **File → Open recent** lists your last 10 maps.
- **Autosave**: every 3 minutes while there are unsaved changes, the map is saved to `autosave/` next to the exe. Change the interval in `anvil_settings.json` with `autosave_minutes`; 0 turns it off.
- **Recovery**: if Anvil closed with unsaved work, a notice at the top offers to recover it from the autosave.

## Half-Life / Source content

**Content** (menu bar), or **File → Half-Life / Source content…**, mounts content from Source games. The first time, it auto-detects Garry's Mod, Half-Life 2, CS:S, TF2, Portal and other Source games in your Steam libraries. You can also add:

- a game folder
- a `*_dir.vpk` archive
- a GMod `.gma` addon
- any folder with `models/` and `materials/` (loose GMod addons work, even oddly laid out ones)

Then:

- **Props**: search, then double-click (or *Import & place*). The MDL/VVD/VTX model and its VMT/VTF textures are converted into a normal OBJ + PNGs under `content/`. It's added to the model library, and the Prop tool is selected. It shows textured in the 3D view, exports to Unity with its textures, and uploads to Roblox as a textured `.glb`.
- **Materials**: preview, then *Import as texture*, *Import + apply to selection* or *Import + use as decal*. Normal maps (`$bumpmap`) come along.
- **Import scale**: default 0.07, so a 72-unit HL2 character is about 5 studs. Set it in the Content window.

Supported: VPK v1/v2, GMA v1-3, VTF 7.0-7.5 (DXT1/3/5 and the common uncompressed formats), and MDL v44-49 (Half-Life 2 / GMod / Source SDK 2013).


**No game on this PC?** Mount a game folder from another PC on your home network instead of
installing it.

1. On the PC with the game, share its game folder in Windows (right-click the folder →
   Properties → Sharing). For example `...\steamapps\common\GarrysMod`, read-only.
2. Here, in the Half-Life window, click *Add folder…*, open **Network → that PC** and pick
   the shared folder.
3. Browse its props and materials as if they were local.

Only the props and textures you import are copied to this PC, so it barely uses any space.
The other PC has to be on while you browse.

## Importing Source maps (.bsp)

**File → Import Source map (.bsp)…** brings a Garry's Mod / Half-Life 2 map into the open
map, under one folder named after it:

- **Brushes**: every brush is its own editable mesh (Tab to edit, extrude, cut, CSG), and each
  face keeps its Hammer texture alignment. Faces the game never draws (nodraw, sky, hint)
  are left off.
- **Terrain**: displacements become meshes.
- **Props**: static props and `prop_*` entities become textured props.
- **Lights and spawns**: lights keep their color and strength; player starts become spawns.
- **Brush entities** (doors, breakables, `func_brush`…) go in their own folder.
- **Hidden folders**: clips and invisible walls, and the 3D skybox.

Textures and models come from the map's own packed files first, then from your mounted
content (see above). The report window lists anything that wasn't found, with what
exactly is missing (the material, or the texture file it points at) and what uses it.
Where two brushes overlap with faces in the same plane, the covered part is cut away, as
Source's compiler does. Otherwise they would flicker through each other. Mount the game it
comes from (for example Counter-Strike: Source for `cs_*` / `de_*` textures), then import
again. The whole import is one undo step.

Supported: VBSP versions 19-21 (Garry's Mod, Half-Life 2, Source SDK 2013). Newer maps with
compressed data (CS:GO, recent TF2) aren't supported.

## Export

**Export** window (also in the menu bar):

- **Unity**: an `.obj` + `.mtl` with UVs, copied texture images, normal maps (`map_Bump`) and metal (`Pm`). Lights and spawns go into a `*_AnvilEntities.cs` editor script.
- **Roblox files**: `.rbxmx`, or a Command Bar `.lua` script (or copy it to the clipboard). These map shapes as follows:
  - Box, wedge, cylinder and sphere brushes become native parts.
  - Holed walls become a Model of pieces.
  - Editable meshes become WedgePart triangle pairs.
  - Decals become Decal instances.
  - Plain textures become Texture faces (with offset). Textures with a normal map or Metallic become a MaterialVariant.
- **Roblox Open Cloud upload**: paste an API key that has the **Assets** API with **Read + Write** permission, and set your user or group id. Then upload:
  - textures and normal maps as Decal assets (their ids are written back into the map)
  - the props a map uses, as `.glb` Model assets (inserted by the Command Bar script with InsertService)
  - the whole map as a Model asset; *Copy insert snippet* gives you a one-line Command Bar insert

  The key is kept only in memory unless you tick *Remember*. If you do, it's saved to `anvil_secrets.json` next to the exe, never inside maps or settings. You can also set the `ANVIL_ROBLOX_API_KEY` environment variable instead.

## Tests

```
cargo fmt --all -- --check
cargo test --release
```

Over 160 tests run on every push. They cover:
- **Geometry:** primitive winding, doors, windows, carving, booleans, the knife, extrude and
  weld, wall trim and stairs.
- **Maps:** saving and loading (including old files and saves that fail halfway), packages,
  and copy and paste.
- **Imports:** OBJ, STL, glTF/GLB (including Sketchfab's material kinds), VPK, GMA, VTF, VMT,
  MDL and Source maps, with exact texture alignment, overlapping brushes and missing
  content.
- **Broken input:** thousands of randomly damaged files and map messages give errors, never
  crashes.
- **Exports:** Roblox (`.rbxmx`, Luau, MaterialVariants, entities), Unity (`.obj`/`.mtl`,
  scripts), Blender (`.glb`/`.blend`) and the TRP playtest export, checked by content.
- **Team Create:** joining by room code, approval, live edits, asset transfer, guest map
  imports, quiet and dropped connections, rejoining, and hostile peers.
- **Plugins:** approval, permissions, web access, program limits and memory limits.
- **Baked lighting and effects:** sun shadows across the map, walls blocking lights,
  ambient occlusion, bounce light, repeatable bakes, cancelling, the sample budget,
  rebaking only after edits settle, the renderer using the bake, and each effect.
- **The whole editor:** real editor frames run headless on big maps.

Benchmarks are ignored tests:
```
cargo test --release bench_editor_frames -- --ignored --nocapture
cargo test --release bench_enhanced -- --ignored --nocapture
```
