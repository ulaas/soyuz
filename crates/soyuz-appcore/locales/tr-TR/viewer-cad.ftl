# The CAD viewer (family Scene2D: DXF drawings, DWG facts). Owned by the CAD agent.
viewer-cad-coming = Çizim görüntüleyicisi yolda: bu { $format } dosyası burada çizilecek.

## Facts
viewer-cad-fact-version = Sürüm
viewer-cad-fact-encoding = Kodlama
viewer-cad-fact-codepage = Kod sayfası
viewer-cad-fact-units = Birimler
viewer-cad-fact-extents = Boyutlar
viewer-cad-fact-layers = Katmanlar
viewer-cad-fact-blocks = Bloklar
viewer-cad-fact-entities = Nesneler
viewer-cad-binary = İkili DXF
viewer-cad-ascii = ASCII DXF
viewer-cad-unitless = Birimsiz
viewer-cad-dwg-facts-only = DWG çizimleri burada çizilmez: yalnızca sürüm okunur. Görmek için çizimi DXF olarak kaydedin.

## Warnings
viewer-cad-warn-truncated = Yalnızca ilk { $count } nesne çiziliyor ([viewers] max_entities).
viewer-cad-warn-cycle = { $count ->
    [one] Kendini içeren bir blok atlandı.
   *[other] Kendini içeren bloklara yapılan { $count } başvuru atlandı.
}
viewer-cad-warn-depth = { $count ->
    [one] { $depth } düzeyden derine yerleştirilmiş bir blok atlandı.
   *[other] { $depth } düzeyden derine yerleştirilmiş { $count } blok atlandı.
}
viewer-cad-warn-missing-block = { $count ->
    [one] Olmayan bir bloğa yapılan başvuru atlandı.
   *[other] Olmayan bloklara yapılan { $count } başvuru atlandı.
}
viewer-cad-warn-skipped = Desteklenmeyen türlerden { $count } nesne atlandı ({ $kinds }).
viewer-cad-warn-hidden = { $count ->
    [one] Kâğıt alanındaki ya da görünmez işaretli bir nesne çizilmiyor.
   *[other] Kâğıt alanındaki ya da görünmez işaretli { $count } nesne çizilmiyor.
}

## Viewer
viewer-cad-layers = Katmanlar
viewer-cad-layers-show-all = Tümünü göster
viewer-cad-layer-toggle = { $name } katmanını göster ya da gizle
viewer-cad-empty = Çizilecek bir şey yok
viewer-cad-empty-body = Bu çizimin model alanında nesne yok.
viewer-cad-zoom = %{ $percent }
viewer-cad-entity-count = { $count } nesne
viewer-cad-canvas = { $name } çizimi
viewer-cad-tui-layers = Katmanlar ({ $count } katmandan { $shown } tanesi gösteriliyor):

## Maps and GPS tracks (GPX, KML / KMZ, GeoJSON), drawn by the same viewer
viewer-geo-not-xml = Bu bir { $root } belgesi değil.
viewer-geo-kmz-not-zip = Bu KMZ dosyası bir zip arşivi değil.
viewer-geo-kmz-no-kml = Bu KMZ arşivinde KML belgesi yok.
viewer-geo-bad-json = JSON bozuk (satır { $line }).
viewer-geo-not-geojson = Bu JSON bir GeoJSON değil: "type" alanı yok.
viewer-geo-layer-waypoints = Yol noktaları
viewer-geo-layer-placemarks = Yer işaretleri
viewer-geo-layer-lines = Çizgiler
viewer-geo-layer-areas = Alanlar
viewer-geo-layer-points = Noktalar
viewer-geo-track-n = İz { $n }
viewer-geo-route-n = Rota { $n }
viewer-geo-line-n = Çizgi { $n }
viewer-geo-warn-truncated = Yalnızca ilk { $count } nokta gösteriliyor ([viewers] max_entities).
viewer-geo-warn-bad-coords = { $count ->
    [one] Dünya dışında kalan bir koordinat atlandı.
   *[other] Dünya dışında kalan { $count } koordinat atlandı.
}
viewer-geo-warn-damaged = Dosya bozuk: yalnızca bozuk kısımdan önceki bölüm gösteriliyor.
viewer-geo-fact-name = Ad
viewer-geo-fact-creator = Oluşturan
viewer-geo-fact-tracks = İzler
viewer-geo-fact-routes = Rotalar
viewer-geo-fact-lines = Çizgiler
viewer-geo-fact-waypoints = Yol noktaları
viewer-geo-fact-areas = Alanlar
viewer-geo-fact-points = İz noktaları
viewer-geo-fact-distance = Mesafe
viewer-geo-fact-elevation = Yükseklik
viewer-geo-fact-gain = Toplam tırmanış
viewer-geo-fact-loss = Toplam iniş
viewer-geo-fact-start = Başlangıç
viewer-geo-fact-end = Bitiş
viewer-geo-fact-duration = Süre
viewer-geo-fact-moving = Hareket süresi
viewer-geo-fact-avg-speed = Ortalama hız
viewer-geo-fact-moving-speed = Hareket hızı
viewer-geo-fact-max-speed = En yüksek hız
viewer-geo-fact-bounds = Sınırlar
viewer-geo-fact-more-lines = { $count } çizgi daha
viewer-geo-empty-body = Bu dosyada çizilecek koordinat yok.
viewer-geo-profile = { $name } yükseklik profili
viewer-geo-profile-pick = { $index } / { $count } · [ ve ] ile iz değiştir
viewer-geo-tui-profile = { $name } yüksekliği: { $min } – { $max }
## MIDI piyano rulosu (ajan X, dalga 2)
viewer-cad-midi-fact-format = MIDI biçimi
viewer-cad-midi-format-0 = tek iz
viewer-cad-midi-format-1 = paralel izler
viewer-cad-midi-format-2 = ardışık kalıplar
viewer-cad-midi-fact-title = Başlık
viewer-cad-midi-fact-tracks = İzler
viewer-cad-midi-fact-division = Zamanlama
viewer-cad-midi-ppq = Dörtlük nota başına { $ppq } tik
viewer-cad-midi-smpte = SMPTE { $fps } fps × { $ticks } tik
viewer-cad-midi-fact-duration = Süre
viewer-cad-midi-fact-tempo = Tempo
viewer-cad-midi-bpm = { $bpm } BPM
viewer-cad-midi-bpm-range = { $lo }–{ $hi } BPM ({ $changes } değişiklik)
viewer-cad-midi-fact-time-signature = Ölçü
viewer-cad-midi-fact-key = Ton
viewer-cad-midi-key-major = { $key } majör
viewer-cad-midi-key-minor = { $key } minör
viewer-cad-midi-fact-notes = Notalar
viewer-cad-midi-fact-instruments = Çalgılar
viewer-cad-midi-fact-markers = İşaretler
viewer-cad-midi-fact-lyrics = Şarkı sözü olayları
viewer-cad-midi-percussion = Vurmalı çalgılar
viewer-cad-midi-layer-keys = Tuşlar
viewer-cad-midi-layer-bars = Ölçü çizgileri
viewer-cad-midi-layer-markers = İşaretler
viewer-cad-midi-layer-track = İz { $track }
viewer-cad-midi-layer-channel = Kanal { $channel } · { $instrument }
viewer-cad-midi-warn-format = Bilinmeyen MIDI biçimi { $format }: biçim 1 gibi okundu.
viewer-cad-midi-warn-tracks = Yalnızca ilk { $count } iz okunuyor.
viewer-cad-midi-warn-cut = Dosya bir izin ortasında bitiyor: geri kalanı eksik.
viewer-cad-midi-warn-broken-track = İz { $track } bozuk: yalnızca ilk bölümü gösteriliyor.
viewer-cad-midi-warn-capped = Yalnızca ilk { $count } nota çiziliyor ([viewers] max_entities).
