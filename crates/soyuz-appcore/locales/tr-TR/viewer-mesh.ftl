# The 3D viewer (family Mesh). Owned by the mesh agent.
viewer-mesh-coming = 3B görüntüleyici yolda: bu { $format } modeli burada dönecek.

## Statistics (sidebar, preview facts, Copy)
viewer-mesh-stat-triangles = Üçgen
viewer-mesh-stat-vertices = Köşe
viewer-mesh-stat-size = Boyut
viewer-mesh-stat-area = Yüzey alanı
viewer-mesh-stat-volume = Hacim
viewer-mesh-stat-watertight = Kapalı yüzey
viewer-mesh-stat-degenerate = Bozuk üçgen
viewer-mesh-stat-parts = Parça
viewer-mesh-stat-unit = Birim
viewer-mesh-watertight-yes = Evet
viewer-mesh-watertight-no = Hayır ({ $boundary } açık kenar, { $nonmanifold } manifold olmayan kenar)

## Read errors and warnings
viewer-mesh-err-no-triangles = Modelde üçgen yok.
viewer-mesh-err-not-stl = Bu bir STL dosyası değil.
viewer-mesh-err-bad-ascii-stl = Bu ASCII STL dosyasının bir köşe satırı bozuk.
viewer-mesh-err-ply = PLY başlığı bozuk ({ $detail }).
viewer-mesh-err-ply-counts = PLY başlığı, dosyada olandan fazla veri bildiriyor.
viewer-mesh-err-off = Bu bir OFF dosyası değil.
viewer-mesh-err-off-counts = OFF başlığı, dosyada olandan fazla veri bildiriyor.
viewer-mesh-err-truncated = Dosya erken bitiyor.
viewer-mesh-err-3mf = Okunabilir bir 3MF paketi değil ({ $detail }).
viewer-mesh-err-gltf = Okunabilir bir glTF dosyası değil ({ $detail }).
viewer-mesh-err-fbx = Okunabilir bir FBX dosyası değil.
viewer-mesh-warn-nonfinite = Geçersiz koordinatlı { $count } üçgen gösterilmedi.
viewer-mesh-warn-bad-index = Olmayan köşelere başvuran { $count } üçgen gösterilmedi.
viewer-mesh-warn-truncated = Yalnızca ilk { $limit } köşe / üçgen okundu (Ayarlar → Görüntüleyiciler → En çok öğe).
viewer-mesh-warn-stl-short = Dosya, bildirdiği { $declared } üçgenden { $count } tanesinden sonra bitiyor.
viewer-mesh-warn-depth = { $depth } düzeyden derine yerleştirilmiş parçalar gösterilmedi.

## The viewer tab
viewer-mesh-hint = Döndürmek için sürükleyin · kaydırmak için sağ tuşla sürükleyin · yakınlaştırmak için tekerlek · F sığdır · 0 sıfırla · W tel kafes · S istatistikler
viewer-mesh-renderer-gpu = GPU
viewer-mesh-renderer-cpu = CPU
viewer-mesh-sidebar-stats = İstatistikler
viewer-mesh-sidebar-parts = Parçalar
viewer-mesh-sidebar-warnings = Uyarılar
viewer-mesh-part-unnamed = Adsız
viewer-mesh-part-tris = { $count } üçgen
viewer-mesh-preparing = Model GPU için hazırlanıyor…
