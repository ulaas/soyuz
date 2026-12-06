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

## Maps and GPS tracks (GPX, KML / KMZ, GeoJSON), drawn by the same viewer
viewer-geo-not-xml = This is not a { $root } document.
viewer-geo-kmz-not-zip = This KMZ file is not a zip archive.
viewer-geo-kmz-no-kml = This KMZ archive holds no KML document.
viewer-geo-bad-json = The JSON is damaged (line { $line }).
viewer-geo-not-geojson = This JSON is not GeoJSON: it has no "type".
viewer-geo-layer-waypoints = Waypoints
viewer-geo-layer-placemarks = Placemarks
viewer-geo-layer-lines = Lines
viewer-geo-layer-areas = Areas
viewer-geo-layer-points = Points
viewer-geo-track-n = Track { $n }
viewer-geo-route-n = Route { $n }
viewer-geo-line-n = Line { $n }
viewer-geo-warn-truncated = Only the first { $count } points are shown ([viewers] max_entities).
viewer-geo-warn-bad-coords = { $count ->
    [one] A coordinate outside the globe was skipped.
   *[other] { $count } coordinates outside the globe were skipped.
}
viewer-geo-warn-damaged = The file is damaged: only the part before the damage is shown.
viewer-geo-fact-name = Name
viewer-geo-fact-creator = Created by
viewer-geo-fact-tracks = Tracks
viewer-geo-fact-routes = Routes
viewer-geo-fact-lines = Lines
viewer-geo-fact-waypoints = Waypoints
viewer-geo-fact-areas = Areas
viewer-geo-fact-points = Track points
viewer-geo-fact-distance = Distance
viewer-geo-fact-elevation = Elevation
viewer-geo-fact-gain = Elevation gain
viewer-geo-fact-loss = Elevation loss
viewer-geo-fact-start = Start
viewer-geo-fact-end = End
viewer-geo-fact-duration = Duration
viewer-geo-fact-moving = Moving time
viewer-geo-fact-avg-speed = Average speed
viewer-geo-fact-moving-speed = Moving speed
viewer-geo-fact-max-speed = Top speed
viewer-geo-fact-bounds = Bounds
viewer-geo-fact-more-lines = { $count } more lines
viewer-geo-empty-body = This file has no coordinates to draw.
viewer-geo-profile = Elevation profile of { $name }
viewer-geo-profile-pick = { $index } of { $count } · [ and ] switch tracks
viewer-geo-tui-profile = Elevation of { $name }: { $min } – { $max }
