# The spreadsheet / CSV viewer (family Grid). Owned by the grid agent.
viewer-grid-coming = The table viewer is on its way: this { $format } file will show as a grid here.

## Facts (preview pane and info card).
viewer-grid-fact-sheets = Sheets
viewer-grid-fact-size = Size
viewer-grid-size = { $rows } rows × { $cols } columns
viewer-grid-fact-formulas = Formulas
viewer-grid-fact-delimiter = Delimiter
viewer-grid-fact-encoding = Encoding
viewer-grid-fact-header = Header row
viewer-grid-fact-dates = Dates
viewer-grid-1904 = 1904 date system
viewer-grid-yes = Yes
viewer-grid-no = No
viewer-grid-delim-comma = Comma
viewer-grid-delim-tab = Tab
viewer-grid-delim-semicolon = Semicolon
viewer-grid-delim-pipe = Pipe
viewer-grid-csv-sheet = Data
viewer-grid-sheet-n = Sheet { $n }

## Warnings and errors.
viewer-grid-truncated = Only the first cells are shown: the sheet has more than [viewers] max_cells allows.
viewer-grid-damaged = Part of the sheet is damaged: the cells before the damage are shown.
viewer-grid-no-content = The spreadsheet has no content part.
viewer-grid-no-sheets = The workbook has no sheets to show.
viewer-grid-not-xls = Not an Excel 97–2003 workbook.
viewer-grid-encrypted = The workbook is password-protected.
viewer-grid-sheet-loading = Reading { $sheet }…
viewer-grid-sheet-failed = { $sheet } could not be read: { $error }
viewer-grid-empty-sheet = This sheet is empty.

## The viewer.
viewer-grid-find-hint = Find in sheet
viewer-grid-goto-hint = Cell, e.g. B12 or Sheet2!A1
viewer-grid-find = Find
viewer-grid-goto = Go to
viewer-grid-no-match = No match
viewer-grid-no-sheet = No sheet by that name
viewer-grid-bad-ref = Not a cell reference
viewer-grid-sheets = Sheets
viewer-grid-hidden = hidden
viewer-grid-selection = { $rows } × { $cols } selected
viewer-grid-sum = Sum { $sum }
viewer-grid-count = Count { $count }
viewer-grid-sheet-tab = Sheet { $name }

## SQLite databases (read-only).
viewer-grid-sqlite-not-db = Not an SQLite 3 database.
viewer-grid-sqlite-blob = <blob { $bytes } bytes>
viewer-grid-sqlite-schema = Schema
viewer-grid-sqlite-objects = Tables and views
viewer-grid-sqlite-col-type = Type
viewer-grid-sqlite-col-name = Name
viewer-grid-sqlite-col-table = Table
viewer-grid-sqlite-col-sql = SQL
viewer-grid-sqlite-fact-tables = Tables
viewer-grid-sqlite-fact-views = Views
viewer-grid-sqlite-fact-indexes = Indexes
viewer-grid-sqlite-fact-triggers = Triggers
viewer-grid-sqlite-fact-page-size = Page size
viewer-grid-sqlite-fact-pages = Pages
viewer-grid-sqlite-fact-free-pages = Free pages
viewer-grid-sqlite-fact-user-version = User version
viewer-grid-sqlite-fact-app-id = Application ID
viewer-grid-sqlite-fact-journal = Journal
viewer-grid-sqlite-journal-wal = Write-ahead log (WAL)
viewer-grid-sqlite-journal-rollback = Rollback journal
viewer-grid-sqlite-fact-written-by = Written by SQLite
viewer-grid-sqlite-many-objects = The database has more tables and views than can be listed: only the first ones are shown.
viewer-grid-sqlite-wal-pending = Recent changes in the database's -wal file are not shown (the file is read as it is on disk, without touching it).
viewer-grid-sqlite-reading = Reading rows…
viewer-grid-sqlite-too-many-rows = Only the first 1,048,576 rows can be shown.

## Settings: [viewers.sqlite_view].
settings-viewers-sqlite-group = SQLite databases
settings-viewers-sqlite-page = Rows per page
settings-viewers-sqlite-page-desc = Rows read at a time while scrolling a table (fewer when the table is wide).
settings-viewers-sqlite-system = Show system tables
settings-viewers-sqlite-system-desc = Also list SQLite's own tables, such as sqlite_sequence and sqlite_stat1.
