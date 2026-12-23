# Changelog

## Unreleased

### Your own hand poses (Gun, Item and Wearable Maker)
- **Edit fingers on the hand.** Select a grip and press it: the game's pose is copied, and dots
  appear on the hand in the 3D view. Drag a fingertip to bend the whole finger, a joint to bend
  up to there, sideways to spread it. **Move hand** and **Turn hand** place the whole hand. The
  exact degrees of the picked finger are in the panel. Fingers stop where a real one does.
- **Wrap fingers** closes every finger until it touches your model (the index finger stays for
  the trigger on a main grip).
- **Save poses and use them again**: name one, Save, and it's under **My poses** for every gun
  and item, to use, rename or delete. **Copy pose** / **Paste pose** moves one between grips; the
  copy is that grip's own, so you can fit it without changing the first.
- Both hands the same (mirrored), or each its own. The curl sliders are still there for a
  game pose you only want a little more open or closed.
- **Hands into a finished pack** (next to Export gun) puts your poses into a pack that has more in
  it than your map, such as added stocks or mounts, and changes nothing else.
- Packs carry the pose as finger bones, which H3VR2Lib already reads.

### Models come in as separate parts
- **A file with several objects (.fbx, .glb/.gltf, .obj) imports as separate, named parts in one
  group**, for maps, props, guns, items and wearables: Add model, Import model in the Gun and
  Item Maker, dropping a file on the window, and the `add_objects` MCP tool. Every part keeps its
  place, pivot and materials and can be moved, hidden, tagged or deleted alone. The **Import
  model** window lists the parts first: untick what you don't want, or pick **As one piece**.
- **A single mesh can be split** into loose pieces or by material, when it's imported or later:
  right-click > Split model, or **Split selected** in the Makers. Pieces keep their role.
- **The Gun and Item Maker suggest a role for each part from its name** ("Slide", "mag_body",
  "Trigger"...). Check them in the list and change any that are wrong.
- Parts are saved as links into the model file, so they export, pack and share like any other
  model. Old maps and library models open as they were.
- A Blender .fbx imported as one piece now stands up instead of lying on its side. Maps that
  already have one keep it the way it was, so nothing you turned by hand moves.
- Pictures an .fbx uses are now packed with a map package.

### Gun Maker
- **Hold a handguard anywhere along its length**, not only in one place: select the Support grip
  and press it. Anvil measures the handguard and marks both ends, which you can move; the hand can
  slide along it, or stay where it took hold. `anvil --grab-lines in.mustard out.mustard` adds it
  to a finished pack. New in the game too, so try it on one gun first.
- The Gun and Item Maker windows open taller, at the left of the view, and fold the step list away for
  a map that has every step done.
- **Grip angle**: type the real grip's angle and the game turns the hand to it. A grip can also
  borrow another game gun's hand pose, and grabs your gun has no use for can be switched off.
- **Turn the hand with the arrow**, for a grip at another angle than the base gun's.
- **Other grab 1-4** move any other of the base gun's grabs onto your model.
- The hand on a grip now shows at the angle the game gives it.
- **Self-loading action** and a **Loading port** point turn a pump base into a semi-auto
  tube-fed gun.
- **A magazine's rounds sit inside its own shell** instead of where the base magazine has them.
  `anvil --fit-rounds in.mustard out.mustard` does it for a finished pack.

### Wearable Maker
- **Shirt and Pants slots**, for the Clothing+ plugin.

### Footlong levels
- **Breakable door and window** prefabs, a **sosig raid outfit** option, and number options in
  the Inspector.

### Models and export
- **Imported models keep their own shading.** Anvil threw away the normals in glTF, FBX and
  OBJ files and smoothed every edge under 60° again, so crisp machined parts came out soft
  and blotchy. On **Auto** at 60° (the default) the file's own normals are now used in the
  3D view, the light bake, the Footlong packs, the Unity and Blender exports and Roblox
  model uploads. Flat, Smooth or any other angle still replaces them. Re-export a gun, item
  or level to get the change. "Edit as mesh" still makes its own.
- A model's ambient occlusion is exported, so its crevices stay dark in the game.

The new pack options (hand poses, grip angle, self-loading action, rounds, clothing slots,
breakables) need a current H3VR2Lib.

## 1.2.5

### Wearable Maker
- **Chest slot** for shirts, vests and chest rigs. A chest piece rides the sosig's torso
  like a backpack, so a shirt or rig and a backpack can be worn at the same time. New
  **Shirt / vest / chest rig** start (built on the HEDC sling base). Only one chest piece
  can be worn at a time. Needs FootlongMods 1.4.12 or newer (it already reads the slot).
- Changing the base of a chest piece to another torso wearable keeps it in the Chest slot.
- A warning when the base is a game chest rig, whose worn model is a separate fitted
  model: build torso pieces on a backpack base instead.

## 1.2.4

### Gun Maker, Item Maker and Wearable Maker
- **Small parts export again.** Imported models (Sketchfab, glTF, FBX, OBJ) lost every
  triangle smaller than about 5 cm² when exported, so triggers, bolts, safeties, magazines
  and even whole small guns came out as empty part files and showed nothing in game.
  Only true slivers are dropped now. Re-export any gun, item or wearable pack made with
  1.2.3 or older.

## 1.2.3

### Controls
- **Roblox Studio-style controls** are the new default: WASD / Q E fly the 3D camera whenever
  the mouse is over it (Shift = slower), scroll zooms toward the cursor, `,` / `.` orbit the
  focused selection, Ctrl+1-4 select / move / scale / rotate, Ctrl+L local axes, Ctrl+U
  ungroup, Ctrl+Shift+G / N / I union / subtract / intersect, Ctrl+R / Ctrl+T turn / tilt 90°,
  Alt+A anchor. In the Objects list Ctrl+click adds one and Shift+click selects a range.
- **Settings > Controls & shortcuts:** switch back to the **Classic Anvil** keys, or change any
  key (conflicts are flagged). Menus, tooltips and the F1 sheet show the keys you use.

### Editing
- **Union / Subtract / Intersect buttons** at the right end of the top toolbar (they light up
  once two or more objects are selected; the first selected is the one that changes).

### Wearables
- **Wearable Maker** (File > Wearable Maker): make hats, helmets, glasses, masks and
  backpacks from a game wearable, shown on a see-through sosig body at the spot the game
  wears it, and export them as .mustard packs. FootlongMods 1.4.12 or newer wears them.

### Mesh editing
- **Everything is editable with the mesh tools:** Tab (or *Edit as mesh* in the Inspector)
  turns an imported model or a decal into an editable mesh that looks exactly the same:
  every face keeps the model's picture and UVs, shared corners are welded and flat triangle
  pairs become quads. The Faces tool and the Knife take models and decals too.

### Importing
- **FBX models** can be added like any other model (Add models, Gun Maker, Item Maker), with
  their embedded or linked textures.
- **Detailed textured models keep their textures.** Models with too many edges for a
  wireframe (most Sketchfab downloads, big map parts) used to lose every texture in the
  3D view, thumbnails and exports.
- **Sketchfab "source" downloads** (`source/*.fbx` + `textures/`): pictures named after a
  material (`Ruger_Base_color.png`, `DefaultMaterial_Normal.png`) are used when the FBX
  doesn't link them; a single-material model with a broken link takes the base color
  picture in its textures folder.
- **FBX embedded textures**: a picture embedded once is used by every texture that names it,
  ASCII FBX embedded pictures (base64) are read, and `<name>.fbm` folders are searched.
- **glTF**: pictures read the UV set they name (`texCoord`) and `KHR_texture_transform`;
  TEXCOORD_1 is only taken as lightmap UVs when no picture uses it.
- **Mounted Source props** show their textures in the content browser preview.

### Speed
- **Big imported maps**: the sun shadow map draws detailed models from their simpler
  versions and each strip only from the triangles that reach it; turning the camera or
  moving an object on a 3.6 million triangle map is several times faster.
- **Import map model** reads the file in the background while the options show, and builds
  the props' meshes in the background after Import (also when opening a map that uses them).

### Smooth shading
- **Shading** in the Inspector: Flat, Auto (smooth below an angle, 60° by default) or Smooth,
  for any object. The 3D view now draws smooth shading (spheres, cylinders and imported
  models look round, box edges stay crisp), the same normals the Blender export already used.
  The Unity export writes them too.

### Modeling tools (mesh edit mode)
- **Inset** faces, **Loop cut** across a strip of quads, **Subdivide** and **Smooth subdivide**
  (Catmull-Clark). Meshes stay watertight and per-face textures follow their faces.

### Free PBR materials plugin
- New bundled panel plugin: search Poly Haven or ambientCG and download CC0 materials (1K/2K)
  straight into the map's textures, with normal, roughness and metalness maps.
- Plugins can call `import_texture(name, color, normal, roughness, metalness)`.

### Terrain
- New **Terrain** tool: make a terrain, sculpt it (raise, lower, smooth, flatten, random
  hills) and paint up to four texture layers that blend per pixel in the 3D view.
- Terrains save, sync in Team Create, export (main layer per triangle) and convert to
  editable meshes.

## 1.2.2

### Changes
- **Footlong packs can be up to 2 GB** (was 150 MB) for levels, guns and items.
  FootlongMods 1.4.10 or newer is needed on the headset to load packs over 150 MB.

## 1.2.1

### Fixes
- **Maps keep their textures when files move.** A map saved by an Anvil run from somewhere
  else (straight out of a .zip / .rar, another PC, or a moved folder) pointed every texture
  and prop at a folder that no longer existed, and exports silently left them out. Opening a
  map now finds them again in this Anvil's folders, next to the map, or in an opened
  package (.anvilpak) by file name.

## 1.2.0

### Importing
- **Import map model (FBX, glTF, OBJ)** in the File menu: a level modelled in Blender comes in
  with every object's materials, textures and UVs, Y up, in real size. Objects named `*_col`
  or `UCX_*` are collision only, `*_nocol` have no collision.
- **BSP import** skips volume-only brush entities, so Source maps no longer bring in
  invisible walls.

### Editing
- The **transform gizmo** (move / rotate / scale handles) is on from the start.
- Console tools run without flashing a window.

### MCP
- `import_model` reports parts that came in without a texture.
- `render` hides collision-only boxes.

### Footlong (H3VR2) tools, off by default
Turn them on in **Settings > Footlong (H3VR2) tools**. While they're off, none of this shows in
the menus, toolbar, Export or Settings.
- **Footlong level export (.mustard)** in the Export window: the textured scene with PBR
  materials and collision, player and enemy spawns, the game's bullet surface per object,
  a navmesh so sosigs can walk, and optional **baked lightmaps** with light probes (indoor
  and outdoor presets). The pack's id and folder come from the export file name.
- **Footlong prefabs:** place the game's own VendOS, ATMs, Tippy terminals, doors and lights
  by reference (no game files are exported). Sosig spawns pick the sosig by name, with side,
  neutral and behaviour (idle, wander, guard, patrol).
- **Gun Maker** and **Item Maker** (File menu, each in a new window): start from the game's
  own model with its gloves, poses and every point the game has, labelled. Reskins,
  attachments, sounds and settings; custom items with pocket sizes.
- **H3VR2 game files:** copy your own game content from the headset (adb) to build against.
  It is never exported.
- Command line: `anvil --export-mustard <map.anvil> <out.mustard> [--bake] [--preset indoor|outdoor]`,
  `--export-gun` and `--export-item`.

## 1.1.0

### Rendering
- **Enhanced preview** (the new **Enhanced** toggle in the 3D view's title strip, or View →
  3D lighting). It shows the map with baked lighting and post-processing, and Anvil's own
  playtest uses the same look.
- **Baked lighting.** The light that doesn't move is traced once through the whole map, in
  the background, and reused every frame:
  - sun shadows everywhere (the normal view's shadows only reach a set distance from the
    camera),
  - shadows from Light objects (in the normal view their light goes through walls),
  - ambient occlusion,
  - one bounce of colored light.

  It rebakes after the map or the light changes, once edits stop for a moment, and the
  title strip shows its progress. A Normal bake took 2.7 s on a 3,000-block map
  and 4.5 s on a Source map (gm_low_budget_abandoned_town).
- **Post-processing:** edge smoothing, bloom, soft highlights, and color grading (exposure,
  contrast, saturation, warmth, vignette), all adjustable in Settings > Viewports. Grading
  happens while pixels are shaded; bloom and the vignette are drawn by the graphics card.
- **Speed.** With a finished bake, frames draw about as fast as the normal view on High.
  Measured in one big 3D view: 70 ms against 78 ms on the 3,000-block map, 45 against 55 ms
  on the Source map, with fewer slow frames (no shadow map to rebuild).
- **MCP:** the `render` tool takes `"enhanced": true` to render with baked lighting and
  effects.

## 1.0.0

### Interface and usability
- **A consistent look in every theme.** All five themes (Dark, Light, Hammer grey,
  Midnight blue, High contrast) share one style:
  - spacing and text sizes
  - 22 px click targets
  - smaller headings
  - subtle corners and window shadows

  The default dark theme is a neutral, low-glare charcoal with clearer panel separation.
  Accent colors and theme settings carry over.
- **Toolbar row** under the menus, gathering controls that were spread over the menu bar,
  the left panel and the Select tool's settings:
  - Playtest
  - Collisions, and Move / Rotate / Scale with Local / Global
  - The grid with Snap, and the work plane
  - 4 views / 1 view
- **Tools** are grouped (Edit, Build, Place, Gameplay, Plugins) in an even grid that shows
  each tool's key, with its hint on hover.
- **Object list:**
  - Search by name or type.
  - Folders collapse, and have their own eye button.
  - Right-click an object to focus, hide or delete it.
  - Right-click a folder to rename, hide or ungroup it.
  - Double-click an object to focus it.
  - Selecting something in a view reveals it in the list.
- **Inspector and Objects** sit in one panel with a draggable split between them.
- **Models and Textures** in the left panel are collapsible sections.
- **Status bar:** the message can't be pushed off screen any more.
- **Notices** (recover unsaved work, update ready) use the theme's colors.
- **Eye icons** follow the theme. They were invisible on the light theme.
- **Ctrl+Space** maximizes the view under the mouse, and goes back.

### Performance
Measured with a new headless benchmark that runs real editor frames at 1920×1080
(`bench_editor_frames`). Median frame times on a 3,000-object textured map:

| | Before | After |
|---|---|---|
| Idle | 43.8 ms | 9.8 ms |
| Orbiting the 3D view | 51.7 ms | 13.6 ms |
| Everything selected | 69.9 ms (worst 158) | 17.1 ms (worst 74) |
| One object selected | 49.3 ms | 9.3 ms |

On the real Source test map, idle frames went from 4.9 to 1.4 ms. The changes:
- **Object list:** draws only the rows on screen. It used to lay out every row every frame.
  Folder counts are worked out once per frame, and selection checks use a set (they
  scanned the whole selection for every row).
- **2D views:**
  - Each view reuses its wireframe until the view, the scene or the selection changes.
  - Edges that fall on the same line in a flat view are drawn once.
  - Selection checks use a set.
- **Inspector:** copies the selection for its undo step only when an edit can start. It used
  to copy every selected object every frame.
- **3D scene cache:** checks textures without formatting them into a string every frame.

### Editing
- **Saves are all or nothing.**
  - Maps, settings, saved secrets and `.anvilpak` packages are written to a temporary file
    and swapped in, so a crash, a full disk or a power cut mid-save leaves the last good
    file. Before, an interrupted save cut the map short.
  - Saving over a map keeps the previous version as `.bak`.
- **Recovering an autosave** is labelled clearly ("Unsaved work found · Recover it").

### Team Create
- **Rejoin.** If a guest's connection drops, the Team window offers *Rejoin* with the same
  room code (or address). You get the room's current map.
- Every Team Create test still passes: joining by code, approval, live edits, asset
  transfer, guest map imports, quiet and dropped connections, and hostile peers.

### Plugins and MCP
- **Plugin memory limits.** Scripts now have caps on string, array and map size and on
  expression depth, alongside the existing operation and call-depth limits. A runaway or
  hostile script gets a logged error instead of using up all memory.
- The plugin API, plugin approval and the MCP server work as before.

### Security
- The release checks above (all-or-nothing saves, plugin memory limits) also cover
  security.
- Reviewed and unchanged:
  - the live-sync server only listens on this PC
  - updates come only from GitHub and are checked against their SHA-256
  - package extraction refuses `../` paths and counts real bytes against zip bombs
  - Team Create downloads land in a sandbox folder under cleaned-up names

### Bug fixes
- A damaged VTF texture whose header claimed too many mip levels or frames overflowed an
  integer. Release builds read garbage offsets; debug builds crashed. Found by the new
  damaged-file test, and now an error.
- Eye icons in the object list were hard-coded light grey (invisible on the light theme).
- The "ANVIL" title in the menu bar was a fixed pale blue, nearly invisible on the light
  theme; it's deep blue there now.
- Selecting thousands of objects slowed every frame to a crawl (selection checks were
  O(n²) in the object list, the 2D views and box selection).
- A test race where two tests wrote to the same folder.

### Other improvements
- **Formatting:** the code is formatted with rustfmt in the project's own style
  (`rustfmt.toml`), and CI checks formatting.
- **`build.bat`:**
  - The package now includes LICENSE and CHANGELOG, like the GitHub release.
  - It writes the SHA-256 in lowercase, as the release workflow does.
- **New tests:**
  - the object list
  - the selection copy
  - the scene cache's texture checks
  - the whole editor running headless on a big map
  - all-or-nothing saves
  - plugin memory limits
  - rejoining a room
  - thousands of damaged files

## 0.4.0

### Team Create
- **Room codes.** *Create room* gives you one code, like `ABCD-EF23`. Friends type it under
  *Join a room* and press Join; nobody types an IP address. You still click Allow for each
  person.
  - The code finds the room on your home network and on VPNs: Tailscale, ZeroTier,
    Radmin and Hamachi.
  - There is no Anvil server, so a code can't reach a PC across the plain internet. For
    that, *Advanced* still has join-by-address (with a forwarded port).
  - Older Anvil versions can't join 0.4.0 rooms; both sides get a clear version message.
- **Importing a map while in a room works.** Before, a file dialog open for over 10 seconds
  dropped you from the room. The host was dropping guests after just 10 seconds of
  silence, not the 90 it was meant to.
  - Connections now send a keep-alive ping in the background.
  - The *Import Source map* file picker no longer freezes the window.
  - Host or guest can import. Everyone gets every brush, prop, light, spawn, folder and
    texture, can edit it, and stays connected.
  - Texture and model downloads after a big import no longer trip the flood limit.
- Undo history stays light when someone else imports a whole map (it no longer copies
  thousands of objects into every undo step).

### Source map (.bsp) import
- **Fixed textures that looked like a mess.** Overlapping brushes left two visible faces
  in the same spot, and they flickered and striped into each other. Where faces overlap
  in a plane, the covered part is now cut away, like Source's own compiler does. The test
  map had 87 such pairs; now it has none.
- Each face's Hammer alignment is now checked against Source's formula at every triangle
  corner: rotated, scaled, mirrored and offset textures, non-square textures, far-negative
  coordinates and slanted faces. The UV editor shows exactly what the 3D view draws.
- **Missing content is named.** The report says what's missing and what uses it: the
  material, or the texture file it points at. For example: `de_cbble/grassdirt: its texture
  de_cbble/grassfloor01 isn't installed (used by 40 brush faces, prop tree_small x2)`.
  The status says when an import had missing textures.
- Roblox exports of imported faces keep the right tile size (Roblox textures can't rotate
  or shear, so offsets start at the part's corner).

### Transparency
- **Inspector: Transparency for props.** Solid, Cut out (leaves, fences, grates) or
  See-through (glass), for the whole model. Use it for props imported before transparency
  existed, or whose material didn't say.
- **Inspector: Texture transparency** for walls and meshes, using the texture's own setting
  (the same one as in the Textures window).
- Half-Life materials with `$alphatest` / `$translucent` keep it on imported map brushes and
  props. A picture with alpha but no such setting stays solid; Anvil doesn't guess.

### Wall tool
- **Automatic trim.** *Add trim to new walls* in the Wall tool settings adds a baseboard
  and/or crown to both sides of each wall you draw.
  - It uses the Trim settings' size and color.
  - Where walls meet, the strips run on so the corners close.
  - Doors and windows cut through it like building trim.
  - The wall and its trim are one undo step, and the settings are saved.

### Sketchfab
- **Models no longer come in white.** Many Sketchfab models use the older
  specular/glossiness material, or plain colors with no picture; both were ignored.
  - Their textures and colors load now.
  - A texture's color tint is applied too.
- **Faster downloads:**
  - Sketchfab offers a .glb and a zipped .gltf of each model, and the plugin now takes the
    smaller one. On tested models that was 4 MB instead of 30, and 18 MB instead of 48.
  - It remembers which kind of token works, so there's no failed request before every
    download.
  - Connections are reused instead of a new secure connection per request.
  - Unzipping happens in the background.
  - The model is parsed and its textures decoded in the background before you place it, so
    placing it doesn't freeze the editor.
- Downloads show progress and have a **Cancel** button. A dropped connection or a busy
  server is retried twice. A cancelled or failed download never leaves a partial file.

### TRP playtest export
- The player now starts facing the way the spawn pad faces. It used to face the mirror
  direction.
- Every spawn pad is exported as a start (`start anvil`, `start anvil 2`, …).
- A map with no spawn starts on top of whatever is under its middle.

## 0.3.0

- **Import Source maps (.bsp).** Use *File → Import Source map (.bsp)…* for Garry's Mod and
  Half-Life 2 maps.
  - Every brush becomes its own editable mesh, with each face's Hammer texture alignment
    kept exactly.
  - Displacements come in as terrain meshes.
  - Static props and `prop_*` entities come in as textured props.
  - Lights, spawns and brush entities come in too.
  - Clips, invisible walls and the 3D skybox go into hidden folders.
  - Textures packed into the map are used.
  - A report lists anything your mounted content doesn't have, and the whole import is one
    undo step.
- **MCP:** a new `import_bsp` tool.
- **Faces can keep an exact texture alignment** (planar axes). Imported Source faces use it.
  The UV editor and every export follow it.
- **Security:** paths read from game files can no longer contain `..` or drive letters. A
  bad addon or map could otherwise have written files outside Anvil's content folder.

## 0.2.9

- **Transparent textures work everywhere now.** Before, only decals used a picture's
  transparency; fences, leaves, grates and glass on props drew solid.
  - **Cut out:** the picture's see-through pixels are holes. Use it for chain-link, foliage
    and lattice.
  - **See-through:** blended, like glass.
  - Each texture in the Textures window has a *Transparency* setting.
  - Half-Life / GMod materials bring their own (`$alphatest` / `$translucent`).
  - OBJ models use `map_d` and glTF models use `alphaMode`.
  - Props imported before this update: import them once more to pick up their
    transparency.
- **MCP:** `set_texture_scale` also sets a texture's transparency, and `import_texture`
  reports it.

## 0.2.8

- **MCP server (`anvil.exe --mcp`)** so an AI assistant can build maps.
  - **Maps:** new, open and save.
  - **Building:** buildings from an outline, door and window cuts, and gable, hip or flat
    roofs.
  - **Objects:** brushes, props, lights and spawns.
  - **Content:** search the mounted Half-Life / GMod content, and import its textures and
    models.
  - **Checking:** render a view.

## 0.2.7

- **Copy and paste:**
  - **Ctrl+C / Ctrl+X / Ctrl+V** copy, cut and paste objects, with their textures.
  - Pasting puts them where your mouse is (on the surface under it in 3D), or one
    grid step over when the mouse isn't over a view.
  - It goes through the system clipboard, so it works between two Anvil windows too.
- **Ctrl+D duplicates in place.** The copies stay exactly where the originals are,
  selected, ready to move (it used to shift them a grid step).
- **Mesh edit mode (Tab):**
  - **Edge mode:** 1 Vertices, 2 Edges, 3 Faces. What's selected carries over when you
    switch.
  - **Alt+click selects a loop:** an edge loop in edge mode (its vertices in vertex
    mode), or a ring of faces in face mode.
    - The loop goes straight on through four-edge vertices and follows a hole's border.
    - Shift+Alt+click adds to the selection.
  - Deleting edges deletes the faces they border.

## 0.2.6

- **Placing props:**
  - Props, lights, spawns and prompts drop the moment you press the mouse. Before, they
    waited for the release, and a slight wiggle while clicking turned the click into a
    drag that placed nothing.
  - **R / Shift+R** turn what you're placing by 15° (Alt+R: 90°), or **Alt+scroll** in
    the 3D view. The preview shows it.
  - The preview no longer rebuilds the model on every mouse move.
  - Picking under the mouse checks the nearest objects first.
- **Autosave can't lose work any more.** Every untitled map used to autosave to the same
  file, so starting a new map overwrote the last one's autosave (and anything imported
  into it) within minutes.
  - Each untitled session now has its own autosave; the newest 15 are kept.
  - At start, Anvil offers to reopen unsaved work that's newer than your last saved map.
- **Object list selection:**
  - **Shift+click** adds or removes one object at a time.
  - **Ctrl+click** selects everything between the last object you clicked and this one.
- **Playtest plugins:** a plugin with `fn playtest()` takes over F5. Shift+F5 is still
  Anvil's own playtest.
  - Such a plugin can export the textured map (`export_scene`).
  - It can also export the collision boxes (`export_boxes`), with door holes kept open
    and ramps turned into steps.
- **Plugin permission `programs: true`:** the plugin may ask you to pick folders and start
  `.exe` programs inside them, asking you Yes / No the first time for each program.
  - It can't start scripts, programs on network shares, or anything it downloaded
    itself.

## 0.2.5

- **3D view much faster again:**
  - It isn't redrawn at all when nothing in it changed (clicking panels, typing, editing
    in the Inspector).
  - While the camera moves, a slow view draws at lower resolution and sharpens the
    moment it stops (Settings > *Faster while moving*).
  - Fog is added while drawing instead of in an extra pass over the screen.
  - Near objects are drawn first, so hidden pixels are skipped.
  - Faster texture sampling, and the finished frame reaches the screen about 5x faster.
  - On a real map, a typical view went from about 40 ms to 26 ms per frame at full
    resolution.
- **Fixed:** jagged steps along the horizon where a big ground ended. The coverage math
  now runs in double precision when a triangle reaches behind the camera.
- **Fixed:** detailed props got dark wireframe outlines in the 3D view; now only
  selected ones do.
- **Older buildings** (made before 0.2.4) get their floor and ceiling refit to the
  outside of the walls when the map is opened. Save to keep it.

## 0.2.4

- **Much faster 3D view on big maps.** A map with 150 detailed props (3.3 million
  triangles) went from 1.2 seconds per frame to about 10-20 ms.
  - Objects off screen or too small to see are skipped.
  - Far away, detailed models are drawn from simpler versions (no visible difference).
  - Triangles are set up on all CPU cores.
  - Each part of the screen only looks at the triangles that touch it.
  - The 2D views draw detailed props as boxes once there are too many lines to draw.
- **Building tool:**
  - Floor and ceiling now cover the walls' full outline, flush with the outside (they
    stopped half a wall short before, leaving a step).
  - Drag a box for a rectangular building (Shift isn't needed any more).
  - Clicked corners keep lines straight (every 45°); Ctrl for any angle. The Wall tool
    works the same way.
- **New Trim tool:** click a wall to add trim at that height. On a building it wraps the
  whole way around, inside or outside.
- The Presets list is gone from the side panel.

## 0.2.3

- **Team Create:** props now arrive textured. Each prop's `.mtl` and texture images are
  sent with its `.obj`, including Half-Life props imported from a mounted game, so
  friends without the game see them properly.
  - The sender only sends `.mtl` and image files from the model's own folder area or
    Anvil's content folder.
  - The receiver only accepts plain file names, written into the model's own sandbox
    folder.
- **Team Create:** Sketchfab models (and any `.glb` / `.gltf`) now arrive textured.
  - A `.gltf` from a zip used to not arrive at all, and a `.glb` over 24 MB didn't either.
    Now they go as one `.gltf` plus its `.bin` and textures.
  - If a model is too big for a transfer, its textures are shrunk step by step
    (2048, then 1024 px…) until it fits.
  - The receiver only accepts a `.gltf` whose every file came with it.
- **Packages** (`.anvilpak`) now include a `.gltf` prop's `.bin` and textures.
- **Sketchfab downloads** no longer get cut off.
  - Every download had 30 seconds in total, so bigger models came out half-written
    (and couldn't be loaded). Now a download takes as long as it needs while data
    keeps coming.
  - A download that stops halfway is reported as failed and leaves no half file behind.

## 0.2.2

- **Fixed:** clicking *Download* in the Sketchfab window failed with "Function not found:
  is_alphanumeric".
- **Fixed:** long model names no longer lose their file extension when downloaded.
- **Sign-in:** downloads work with a personal API token or an OAuth token. Sketchfab's
  download docs only show OAuth, so the plugin tries both.
- **Upgrade:** a broken copy of the plugin from 0.2.0 or 0.2.1 is replaced automatically
  when 0.2.2 starts.
- **Tests:**
  - The whole Sketchfab flow (token, search, .glb and zipped glTF downloads, unzip,
    import) is now tested end to end.
  - A new test makes sure every released plugin version gets upgraded.

## 0.2.1

- **Fixed:** saving your Sketchfab API token failed with
  "Function not found: secret_set". The plugin updates itself the first time 0.2.1
  starts.
- Tests now cover saving and forgetting the token, and check that the updater reads real
  GitHub releases.

## 0.2.0 — first public version

**Building and editing**
- Brushes, presets and walls in four viewports (Top / Front / Side / 3D, plus flat views inside the 3D view).
- Buildings from an outline:
  - walls with clean corners, plus floor and ceiling
  - baseboard and crown trim
  - Shift+drag for exact rectangles
- Doors and windows as boolean holes on walls, floors and meshes, with a live preview and glass panes.
- Polygon tool with a live height drag; editable meshes (vertices / faces, extrude, merge).
- Stairs with stringers and handrails, with prefabs for steps and posts.
- Knife (split / slice), mesh union / subtract / intersect, and 3D text from installed fonts.
- Move / rotate / scale gizmo:
  - Local / Global axes and plane handles
  - optional Collisions that stop parts flush against others
- Per-face textures with tint, scale, offset and rotation; a UV editor; drag-and-drop textures.
- Hide / isolate, right-click menus, randomize scatter, Shift-constrain everywhere.

**Looks**
- Multithreaded software renderer with mipmaps.
- Sun shadows, point lights, ambient occlusion, sky and fog, with quality presets.
- Five UI themes with an accent color.
- Thumbnails for models, textures and Half-Life props.

**Content**
- OBJ / STL / glTF (.glb, .gltf) models.
- Half-Life / Source content mounting (VPK, GMA, MDL, VTF, VMT).
- Shareable `.anvilpak` packages.
- Sketchfab browser plugin.

**Export**
- Roblox: `.rbxmx`, command-bar Luau, and Open Cloud upload.
  - MaterialVariants with normal, roughness and metalness maps.
  - ProximityPrompts and teleports with working Scripts.
  - Invisible spawns.
- Unity: `.obj` + `.mtl` and an entity script.
- Blender: `.glb`, or a real `.blend` when Blender is installed.
- Experimental live sync into Roblox Studio and Blender.

**Together**
- Team Create (host / join) with live edits, floating cameras and colored selections.

**Plugins**
- Rhai scripts: commands, tools, move hooks, gizmos and panels.
- Every new or changed plugin has to be approved before it runs.

**Safety**
- Team Create:
  - invite codes and host approval
  - LAN / VPN only by default
  - guests never see each other's IP
  - strict message checks
- Network share paths are never opened from maps.
- The Roblox API key is encrypted with DPAPI.
- Package size caps, and SHA-256-checked self-updates.
