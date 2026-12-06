# The CAD viewer (family Scene2D: DXF drawings, DWG facts). Owned by the CAD agent.
viewer-cad-coming = The drawing viewer is on its way: this { $format } file will be drawn here.

## Facts
viewer-cad-fact-version = Version
viewer-cad-fact-encoding = Encoding
viewer-cad-fact-codepage = Code page
viewer-cad-fact-units = Units
viewer-cad-fact-extents = Extents
viewer-cad-fact-layers = Layers
viewer-cad-fact-blocks = Blocks
viewer-cad-fact-entities = Entities
viewer-cad-binary = Binary DXF
viewer-cad-ascii = ASCII DXF
viewer-cad-unitless = Unitless
viewer-cad-dwg-facts-only = DWG drawings are not drawn here: only the version is read. Save the drawing as DXF to view it.

## Warnings
viewer-cad-warn-truncated = Only the first { $count } entities are drawn ([viewers] max_entities).
viewer-cad-warn-cycle = { $count ->
    [one] A block that contains itself was skipped.
   *[other] { $count } references to blocks that contain themselves were skipped.
}
viewer-cad-warn-depth = { $count ->
    [one] A block nested deeper than { $depth } levels was skipped.
   *[other] { $count } blocks nested deeper than { $depth } levels were skipped.
}
viewer-cad-warn-missing-block = { $count ->
    [one] A reference to a missing block was skipped.
   *[other] { $count } references to missing blocks were skipped.
}
viewer-cad-warn-skipped = { $count } entities of unsupported types were skipped ({ $kinds }).
viewer-cad-warn-hidden = { $count ->
    [one] An entity in paper space or marked invisible is not drawn.
   *[other] { $count } entities in paper space or marked invisible are not drawn.
}

## Viewer
viewer-cad-layers = Layers
viewer-cad-layers-show-all = Show all
viewer-cad-layer-toggle = Show or hide layer { $name }
viewer-cad-empty = Nothing to draw
viewer-cad-empty-body = This drawing has no entities in model space.
viewer-cad-zoom = { $percent }%
viewer-cad-entity-count = { $count } entities
viewer-cad-canvas = Drawing { $name }
viewer-cad-tui-layers = Layers ({ $shown } of { $count } shown):
