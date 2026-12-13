# The 3D viewer (family Mesh). Owned by the mesh agent.
viewer-mesh-coming = The 3D viewer is on its way: this { $format } model will turn here.

## Statistics (sidebar, preview facts, Copy)
viewer-mesh-stat-triangles = Triangles
viewer-mesh-stat-vertices = Vertices
viewer-mesh-stat-size = Size
viewer-mesh-stat-area = Surface area
viewer-mesh-stat-volume = Volume
viewer-mesh-stat-watertight = Watertight
viewer-mesh-stat-degenerate = Degenerate triangles
viewer-mesh-stat-parts = Parts
viewer-mesh-stat-unit = Unit
viewer-mesh-watertight-yes = Yes
viewer-mesh-watertight-no = No ({ $boundary } open edges, { $nonmanifold } non-manifold)

## Read errors and warnings
viewer-mesh-err-no-triangles = The model has no triangles.
viewer-mesh-err-not-stl = Not an STL file.
viewer-mesh-err-bad-ascii-stl = A vertex line of this ASCII STL is damaged.
viewer-mesh-err-ply = Damaged PLY header ({ $detail }).
viewer-mesh-err-ply-counts = The PLY header declares more data than the file holds.
viewer-mesh-err-off = Not an OFF file.
viewer-mesh-err-off-counts = The OFF header declares more data than the file holds.
viewer-mesh-err-truncated = The file ends early.
viewer-mesh-err-3mf = Not a readable 3MF package ({ $detail }).
viewer-mesh-err-gltf = Not a readable glTF file ({ $detail }).
viewer-mesh-err-fbx = Not a readable FBX file.
viewer-mesh-warn-nonfinite = { $count } triangles with invalid coordinates were left out.
viewer-mesh-warn-bad-index = { $count } triangles pointing at missing vertices were left out.
viewer-mesh-warn-truncated = Only the first { $limit } vertices / triangles were read (Settings → Viewers → Most entities).
viewer-mesh-warn-stl-short = The file ends after { $count } of the { $declared } triangles it declares.
viewer-mesh-warn-depth = Parts nested deeper than { $depth } levels were left out.

## The viewer tab
viewer-mesh-hint = Drag to turn · right-drag to pan · wheel to zoom · F fit · 0 reset · W wireframe · S statistics
viewer-mesh-renderer-gpu = GPU
viewer-mesh-renderer-cpu = CPU
viewer-mesh-sidebar-stats = Statistics
viewer-mesh-sidebar-parts = Parts
viewer-mesh-sidebar-warnings = Warnings
viewer-mesh-part-unnamed = Unnamed
viewer-mesh-part-tris = { $count } triangles
viewer-mesh-preparing = Preparing the model for the GPU…
