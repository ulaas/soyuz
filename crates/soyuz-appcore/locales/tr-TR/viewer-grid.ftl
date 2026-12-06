# The spreadsheet / CSV viewer (family Grid). Owned by the grid agent.
viewer-grid-coming = Tablo görüntüleyicisi yolda: bu { $format } dosyası burada tablo olarak görünecek.

## Facts (preview pane and info card).
viewer-grid-fact-sheets = Sayfalar
viewer-grid-fact-size = Boyut
viewer-grid-size = { $rows } satır × { $cols } sütun
viewer-grid-fact-formulas = Formüller
viewer-grid-fact-delimiter = Ayırıcı
viewer-grid-fact-encoding = Kodlama
viewer-grid-fact-header = Başlık satırı
viewer-grid-fact-dates = Tarihler
viewer-grid-1904 = 1904 tarih sistemi
viewer-grid-yes = Evet
viewer-grid-no = Hayır
viewer-grid-delim-comma = Virgül
viewer-grid-delim-tab = Sekme
viewer-grid-delim-semicolon = Noktalı virgül
viewer-grid-delim-pipe = Dikey çizgi
viewer-grid-csv-sheet = Veri
viewer-grid-sheet-n = Sayfa { $n }

## Warnings and errors.
viewer-grid-truncated = Yalnızca ilk hücreler gösteriliyor: sayfada [viewers] max_cells sınırından fazla hücre var.
viewer-grid-damaged = Sayfanın bir kısmı bozuk: bozulmadan önceki hücreler gösteriliyor.
viewer-grid-no-content = Elektronik tabloda içerik bölümü yok.
viewer-grid-no-sheets = Çalışma kitabında gösterilecek sayfa yok.
viewer-grid-not-xls = Bu bir Excel 97–2003 çalışma kitabı değil.
viewer-grid-encrypted = Çalışma kitabı parolayla korunuyor.
viewer-grid-sheet-loading = { $sheet } okunuyor…
viewer-grid-sheet-failed = { $sheet } okunamadı: { $error }
viewer-grid-empty-sheet = Bu sayfa boş.

## The viewer.
viewer-grid-find-hint = Sayfada bul
viewer-grid-goto-hint = Hücre, ör. B12 ya da Sayfa2!A1
viewer-grid-find = Bul
viewer-grid-goto = Git
viewer-grid-no-match = Eşleşme yok
viewer-grid-no-sheet = Bu adda sayfa yok
viewer-grid-bad-ref = Geçerli bir hücre başvurusu değil
viewer-grid-sheets = Sayfalar
viewer-grid-hidden = gizli
viewer-grid-selection = { $rows } × { $cols } seçili
viewer-grid-sum = Toplam { $sum }
viewer-grid-count = Sayı { $count }
viewer-grid-sheet-tab = { $name } sayfası

## SQLite databases (read-only).
viewer-grid-sqlite-not-db = Bu bir SQLite 3 veritabanı değil.
viewer-grid-sqlite-blob = <blob { $bytes } bayt>
viewer-grid-sqlite-schema = Şema
viewer-grid-sqlite-objects = Tablolar ve görünümler
viewer-grid-sqlite-col-type = Tür
viewer-grid-sqlite-col-name = Ad
viewer-grid-sqlite-col-table = Tablo
viewer-grid-sqlite-col-sql = SQL
viewer-grid-sqlite-fact-tables = Tablolar
viewer-grid-sqlite-fact-views = Görünümler
viewer-grid-sqlite-fact-indexes = Dizinler
viewer-grid-sqlite-fact-triggers = Tetikleyiciler
viewer-grid-sqlite-fact-page-size = Sayfa boyutu
viewer-grid-sqlite-fact-pages = Sayfalar
viewer-grid-sqlite-fact-free-pages = Boş sayfalar
viewer-grid-sqlite-fact-user-version = Kullanıcı sürümü
viewer-grid-sqlite-fact-app-id = Uygulama kimliği
viewer-grid-sqlite-fact-journal = Günlük
viewer-grid-sqlite-journal-wal = Önceden yazma günlüğü (WAL)
viewer-grid-sqlite-journal-rollback = Geri alma günlüğü
viewer-grid-sqlite-fact-written-by = Yazan SQLite sürümü
viewer-grid-sqlite-many-objects = Veritabanında listelenebilecekten fazla tablo ve görünüm var: yalnızca ilkleri gösteriliyor.
viewer-grid-sqlite-wal-pending = Veritabanının -wal dosyasındaki son değişiklikler gösterilmiyor (dosya diskteki haliyle, dokunulmadan okunuyor).
viewer-grid-sqlite-reading = Satırlar okunuyor…
viewer-grid-sqlite-too-many-rows = Yalnızca ilk 1.048.576 satır gösterilebilir.

## Settings: [viewers.sqlite_view].
settings-viewers-sqlite-group = SQLite veritabanları
settings-viewers-sqlite-page = Sayfa başına satır
settings-viewers-sqlite-page-desc = Bir tabloda kaydırırken bir seferde okunan satırlar (tablo genişse daha az).
settings-viewers-sqlite-system = Sistem tablolarını göster
settings-viewers-sqlite-system-desc = SQLite'ın kendi tablolarını da (sqlite_sequence, sqlite_stat1 gibi) listele.
