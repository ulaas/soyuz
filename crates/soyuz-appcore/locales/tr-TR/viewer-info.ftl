# The info card viewer (family Info: certificates, keys, torrents, calendars, contacts). Owned by the info agent.
viewer-info-coming = Kart görüntüleyicisi yolda: bu { $format } dosyası burada özetlenecek.

## Viewer UI
viewer-info-filter-hint = Kartları süz
viewer-info-no-matches = “{ $query }” ile eşleşen bir şey yok.
viewer-info-copied = Kopyalandı
viewer-info-click-copy = Kopyalamak için tıklayın
viewer-info-open-link = Bağlantıyı aç
viewer-info-source-title = Kaynak metin
viewer-info-sections = { $count } kart
viewer-info-more-in-viewer = Görüntüleyicide { $count } kart daha

## Loading problems
viewer-info-empty = Dosyada bu görüntüleyicinin gösterebileceği bir şey yok.
viewer-info-bad-der = DER biçiminde sertifika, istek, iptal listesi ya da açık anahtar değil
viewer-info-bad-blocks = { $count } blok okunamadı.
viewer-info-bad-lines = { $count } satır açık anahtar değil.
viewer-info-truncated = Yalnızca ilk { $count } kayıt gösteriliyor.
viewer-info-no-info-dict = info sözlüğü yok (torrent değil)
viewer-info-no-calendar = VCALENDAR yok (iCalendar dosyası değil)
viewer-info-no-cards = VCARD yok (vCard dosyası değil)
viewer-info-unreadable = (okunamadı)
viewer-info-more = … ve { $count } tane daha
viewer-info-bytes = { $count } bayt
viewer-info-yes = Evet
viewer-info-no = Hayır
viewer-info-present = Var
viewer-info-unnamed = (adsız)
viewer-info-untitled = (başlıksız)
viewer-info-empty-name = (boş)

## Certificates and keys
viewer-info-cert-n = { $n } / { $total } · { $name }
viewer-info-issued-by-n = Bu dosyadaki { $n }. sertifika tarafından verilmiş
viewer-info-self-signed = Kendinden imzalı (veren, sahibin kendisi)
viewer-info-private-key = Özel anahtar
viewer-info-private-hidden = [özel anahtar, gösterilmiyor]
viewer-info-private-warning = Bu dosyada bir özel anahtar var. Gizli tutun.
viewer-info-public-key = Açık anahtar
viewer-info-encrypted = Parolayla şifrelenmiş
viewer-info-not-encrypted = Şifrelenmemiş
viewer-info-badge-valid = Geçerli
viewer-info-badge-soon = Süresi yakında doluyor
viewer-info-badge-expired = Süresi dolmuş
viewer-info-badge-not-yet = Henüz geçerli değil
viewer-info-badge-request = İstek
viewer-info-badge-crl = İptal listesi
viewer-info-badge-ssh-cert = Sertifika
viewer-info-status-valid = Geçerli, { $days } gün kaldı
viewer-info-status-soon = { $days ->
    [0] Bir gün içinde sona eriyor
   *[other] { $days } gün içinde sona eriyor
}
viewer-info-status-expired = { $days ->
    [0] Bugün sona erdi
   *[other] { $days } gün önce sona erdi
}
viewer-info-status-not-yet = { $days ->
    [0] Bir gün içinde geçerli olacak
   *[other] { $days } gün sonra geçerli olacak
}
viewer-info-warn-expired = Bu sertifikanın süresi dolmuş.
viewer-info-warn-not-yet = Bu sertifika henüz geçerli değil.
viewer-info-warn-weak = Zayıf anahtar ya da imza algoritması.
viewer-info-warn-crl-stale = Sonraki güncelleme tarihi geçmiş: bu liste güncel değil.
viewer-info-key-rsa = { $name } { $bits } bit (üs { $exponent })
viewer-info-key-bits = { $name } { $bits } bit
viewer-info-key-sk = Güvenlik anahtarında { $name }
viewer-info-ca = Sertifika yetkilisi
viewer-info-ca-path = Sertifika yetkilisi, yol uzunluğu ≤ { $n }
viewer-info-end-entity = Son kullanıcı (yetkili değil)
viewer-info-critical = Kritik
viewer-info-email = E-posta
viewer-info-other-name = Diğer ad
viewer-info-ca-issuers = Yetkili sertifikası
viewer-info-ku-digital-signature = Dijital imza
viewer-info-ku-non-repudiation = İnkâr edilemezlik
viewer-info-ku-key-encipherment = Anahtar şifreleme
viewer-info-ku-data-encipherment = Veri şifreleme
viewer-info-ku-key-agreement = Anahtar anlaşması
viewer-info-ku-cert-sign = Sertifika imzalama
viewer-info-ku-crl-sign = CRL imzalama
viewer-info-ku-encipher-only = Yalnızca şifreleme
viewer-info-ku-decipher-only = Yalnızca şifre çözme
viewer-info-eku-server = TLS sunucu kimlik doğrulaması
viewer-info-eku-client = TLS istemci kimlik doğrulaması
viewer-info-eku-code = Kod imzalama
viewer-info-eku-email = E-posta koruması
viewer-info-eku-time = Zaman damgası
viewer-info-eku-ocsp = OCSP imzalama
viewer-info-eku-any = Her amaç
viewer-info-k-subject = Sahip
viewer-info-k-issuer = Veren
viewer-info-k-status = Durum
viewer-info-k-valid-from = Geçerlilik başlangıcı
viewer-info-k-valid-until = Geçerlilik sonu
viewer-info-k-serial = Seri numarası
viewer-info-k-version = Sürüm
viewer-info-k-public-key = Açık anahtar
viewer-info-k-key-sha256 = Açık anahtar SHA-256
viewer-info-k-signature = İmza algoritması
viewer-info-k-san = Alternatif adlar
viewer-info-k-basic-constraints = Temel kısıtlamalar
viewer-info-k-key-usage = Anahtar kullanımı
viewer-info-k-eku = Genişletilmiş anahtar kullanımı
viewer-info-k-ski = Sahip anahtar kimliği
viewer-info-k-aki = Yetkili anahtar kimliği
viewer-info-k-crl-dp = CRL dağıtım noktaları
viewer-info-k-aia = Yetkili bilgi erişimi
viewer-info-k-policies = Sertifika ilkeleri
viewer-info-k-other-ext = Diğer uzantılar
viewer-info-k-sha256 = SHA-256 parmak izi
viewer-info-k-sha1 = SHA-1 parmak izi
viewer-info-k-chain = Zincir
viewer-info-k-attribute = Öznitelik
viewer-info-k-this-update = Yayımlanma
viewer-info-k-next-update = Sonraki güncelleme
viewer-info-k-revoked = İptal edilen sertifikalar
viewer-info-k-revoked-serials = İptal edilen seri numaraları
viewer-info-k-certificates = Sertifikalar
viewer-info-k-type = Tür
viewer-info-k-protection = Koruma
viewer-info-k-bits = Bit
viewer-info-k-fingerprint = Parmak izi
viewer-info-k-comment = Açıklama
viewer-info-k-options = Seçenekler
viewer-info-k-algorithm = Algoritma
viewer-info-k-keys = Anahtarlar

## Torrents
viewer-info-trackers = İzleyiciler
viewer-info-trackerless = Yok (yalnızca DHT ve eş değişimi)
viewer-info-tier = Katman { $n }
viewer-info-web-seed = Web kaynağı
viewer-info-files-title = { $count } dosya
viewer-info-bt-v1 = BitTorrent v1
viewer-info-bt-v2 = BitTorrent v2
viewer-info-bt-hybrid = BitTorrent v1 + v2 (karma)
viewer-info-warn-pieces = Parça özetlerinin uzunluğu tutarsız.
viewer-info-k-name = Ad
viewer-info-k-total-size = Toplam boyut
viewer-info-k-files = Dosyalar
viewer-info-k-padding-files = Dolgu dosyaları
viewer-info-k-piece-size = Parça boyutu
viewer-info-k-pieces = Parçalar
viewer-info-k-protocol = Protokol
viewer-info-k-hash-v1 = Bilgi özeti (v1)
viewer-info-k-hash-v2 = Bilgi özeti (v2)
viewer-info-k-info-hash = Bilgi özeti
viewer-info-k-magnet = Magnet bağlantısı
viewer-info-k-private = Özel
viewer-info-k-created-by = Oluşturan
viewer-info-k-created = Oluşturulma
viewer-info-k-source = Kaynak
viewer-info-k-encoding = Kodlama
viewer-info-k-dht-nodes = DHT düğümleri

## Calendars
viewer-info-calendar = Takvim
viewer-info-badge-past = Geçmiş
viewer-info-badge-repeats = Yineleniyor
viewer-info-tz-utc = UTC, yerel saatle gösteriliyor
viewer-info-tz-converted = { $zone }, yerel saatle gösteriliyor
viewer-info-tz-as-written = { $zone }, yazıldığı gibi gösteriliyor (dosyada saat dilimi kuralı yok)
viewer-info-tz-floating = Sabit değil (her yerde aynı saat)
viewer-info-span-days = { $n } gün
viewer-info-span-hours = { $n } sa
viewer-info-span-minutes = { $n } dk
viewer-info-rr-daily = { $n ->
    [one] Her gün
   *[other] { $n } günde bir
}
viewer-info-rr-weekly = { $n ->
    [one] Her hafta
   *[other] { $n } haftada bir
}
viewer-info-rr-monthly = { $n ->
    [one] Her ay
   *[other] { $n } ayda bir
}
viewer-info-rr-yearly = { $n ->
    [one] Her yıl
   *[other] { $n } yılda bir
}
viewer-info-rr-hourly = { $n ->
    [one] Her saat
   *[other] { $n } saatte bir
}
viewer-info-rr-minutely = { $n ->
    [one] Her dakika
   *[other] { $n } dakikada bir
}
viewer-info-rr-on = { $list } günleri
viewer-info-rr-on-day = ayın { $list }. günü
viewer-info-rr-in = { $list } aylarında
viewer-info-rr-last = son { $day }
viewer-info-rr-nth = { $n }. { $day }
viewer-info-rr-nth-last = sondan { $n }. { $day }
viewer-info-rr-count = { $n } kez
viewer-info-rr-until = { $date } tarihine kadar
viewer-info-dates = { $count } tarih
viewer-info-st-confirmed = Onaylandı
viewer-info-st-tentative = Kesin değil
viewer-info-st-cancelled = İptal edildi
viewer-info-st-completed = Tamamlandı
viewer-info-st-needs-action = Yapılacak
viewer-info-st-in-process = Sürüyor
viewer-info-prio-high = Yüksek
viewer-info-prio-medium = Orta
viewer-info-prio-low = Düşük
viewer-info-alarm-at-start = Başladığında
viewer-info-alarm-before = { $time } önce
viewer-info-alarm-after = { $time } sonra
viewer-info-k-starts = Başlangıç
viewer-info-k-ends = Bitiş
viewer-info-k-all-day = Tüm gün
viewer-info-k-duration = Süre
viewer-info-k-time-zone = Saat dilimi
viewer-info-k-location = Konum
viewer-info-k-repeats = Yineleme
viewer-info-k-exceptions = Atlanan
viewer-info-k-organizer = Düzenleyen
viewer-info-k-attendees = Katılımcılar
viewer-info-k-url = Bağlantı
viewer-info-k-description = Açıklama
viewer-info-k-categories = Kategoriler
viewer-info-k-reminder = Anımsatıcı
viewer-info-k-due = Son tarih
viewer-info-k-completed = Tamamlanma
viewer-info-k-progress = İlerleme
viewer-info-k-priority = Öncelik
viewer-info-k-product = Oluşturan uygulama
viewer-info-k-method = Yöntem
viewer-info-k-events = Etkinlikler
viewer-info-k-todos = Yapılacaklar
viewer-info-k-range = Tarihler
viewer-info-k-next = Sıradaki

## Contacts
viewer-info-type-home = ev
viewer-info-type-work = iş
viewer-info-type-mobile = cep
viewer-info-type-fax = faks
viewer-info-type-pager = çağrı cihazı
viewer-info-type-main = ana
viewer-info-type-preferred = tercih edilen
viewer-info-type-other = diğer
viewer-info-photo-skipped = Gösterilmiyor (çok büyük ya da resim değil)
viewer-info-k-nickname = Takma ad
viewer-info-k-organization = Kurum
viewer-info-k-job-title = Unvan
viewer-info-k-role = Görev
viewer-info-k-phone = Telefon
viewer-info-k-email = E-posta
viewer-info-k-address = Adres
viewer-info-k-birthday = Doğum günü
viewer-info-k-anniversary = Yıl dönümü
viewer-info-k-chat = Sohbet
viewer-info-k-note = Not
viewer-info-k-photo = Fotoğraf
viewer-info-k-contacts = Kişiler
viewer-info-k-first = İlk
viewer-info-k-vcard-version = vCard sürümü

## Çalıştırılabilir dosyalar (PE / ELF / Mach-O)
viewer-info-exe-not-executable = PE, ELF ya da Mach-O dosyası değil
viewer-info-exe-partial = Bu dosyanın bazı bölümleri bozuk: yalnızca okunabilenler gösteriliyor.
viewer-info-exe-names-capped = İçe ve dışa aktarılan adların hepsi listelenmiyor ([viewers] max_entities).
viewer-info-exe-portable = Taşınabilir Çalıştırılabilir (PE)
viewer-info-exe-universal = Evrensel ikili dosya
viewer-info-exe-any-machine = Herhangi biri (makineden bağımsız)
viewer-info-exe-little-endian = küçük sonlu
viewer-info-exe-big-endian = büyük sonlu
viewer-info-exe-k-format = Biçim
viewer-info-exe-k-kind = Tür
viewer-info-exe-k-machine = Makine
viewer-info-exe-k-architectures = Mimariler
viewer-info-exe-k-subsystem = Alt sistem
viewer-info-exe-k-timestamp = Derlenme
viewer-info-exe-reproducible = Yeniden üretilebilir derleme ({ $hash } damgası bir özettir)
viewer-info-exe-k-entry = Giriş noktası
viewer-info-exe-k-image-base = Yükleme adresi
viewer-info-exe-k-image-size = Bellekteki boyut
viewer-info-exe-k-linker = Bağlayıcı sürümü
viewer-info-exe-k-os-version = İşletim sistemi sürümü
viewer-info-exe-k-os-abi = İşletim sistemi / ABI
viewer-info-exe-k-dotnet = .NET
viewer-info-exe-k-signature = İmza
viewer-info-exe-signature-present = Var (doğrulanmadı)
viewer-info-exe-signature-none = İmzalı değil
viewer-info-exe-k-pdb = Hata ayıklama sembolleri
viewer-info-exe-k-pdb-id = Hata ayıklama kimliği
viewer-info-exe-k-characteristics = Özellikler
viewer-info-exe-k-interpreter = Yorumlayıcı
viewer-info-exe-k-soname = Kitaplık adı
viewer-info-exe-k-install-name = Kurulum adı
viewer-info-exe-k-build-id = Derleme kimliği
viewer-info-exe-k-stripped = Semboller ayıklanmış
viewer-info-exe-k-symbols = Semboller
viewer-info-exe-symbol-counts = Sembol tablosunda { $symtab }, dinamik { $dynsym }
viewer-info-exe-k-rpath = Kitaplık arama yolu
viewer-info-exe-k-program-headers = Program başlıkları
viewer-info-exe-k-min-os = En düşük işletim sistemi
viewer-info-exe-k-sdk = SDK
viewer-info-exe-k-encrypted = Şifreli
viewer-info-exe-kind-program = Program
viewer-info-exe-kind-dll = Kitaplık (DLL)
viewer-info-exe-kind-driver = Sürücü
viewer-info-exe-kind-efi = EFI programı
viewer-info-exe-kind-object = Nesne dosyası
viewer-info-exe-kind-pie = Program (konumdan bağımsız)
viewer-info-exe-kind-shared = Paylaşılan kitaplık
viewer-info-exe-kind-core = Bellek dökümü
viewer-info-exe-kind-dylib = Dinamik kitaplık
viewer-info-exe-kind-dylinker = Dinamik bağlayıcı
viewer-info-exe-kind-bundle = Paket (eklenti)
viewer-info-exe-kind-dsym = Hata ayıklama sembolleri (dSYM)
viewer-info-exe-kind-kext = Çekirdek uzantısı
viewer-info-exe-sub-native = Yerel (sürücü)
viewer-info-exe-sub-gui = Windows grafik arayüzü
viewer-info-exe-sub-console = Windows konsolu
viewer-info-exe-sub-efi-app = EFI uygulaması
viewer-info-exe-sub-efi-driver = EFI sürücüsü
viewer-info-exe-sub-boot = Windows önyükleme uygulaması
viewer-info-exe-sub-other = Diğer ({ $n })
viewer-info-exe-security = Güvenlik özellikleri
viewer-info-exe-aslr = ASLR (dinamik yükleme adresi)
viewer-info-exe-high-entropy = Yüksek entropili ASLR
viewer-info-exe-dep = DEP (veri çalıştırılamaz)
viewer-info-exe-cfg = Denetim Akışı Koruması (CFG)
viewer-info-exe-cet = CET gölge yığını
viewer-info-exe-no-seh = Yapılandırılmış özel durum işleyicisi yok
viewer-info-exe-force-integrity = İmza denetimi zorunlu
viewer-info-exe-appcontainer = Uygulama kapsayıcısında çalışır
viewer-info-exe-pie = Konumdan bağımsız (PIE)
viewer-info-exe-nx = Çalıştırılamaz yığın
viewer-info-exe-nx-heap = Çalıştırılamaz öbek
viewer-info-exe-exec-stack = Çalıştırılabilir yığına izin var
viewer-info-exe-relro = Salt okunur yer değiştirmeler (RELRO)
viewer-info-exe-relro-full = Tam
viewer-info-exe-relro-partial = Kısmi
viewer-info-exe-version-info = Sürüm bilgileri
viewer-info-exe-v-description = Açıklama
viewer-info-exe-v-company = Şirket
viewer-info-exe-v-product = Ürün
viewer-info-exe-v-file-version = Dosya sürümü
viewer-info-exe-v-product-version = Ürün sürümü
viewer-info-exe-v-original-name = Özgün dosya adı
viewer-info-exe-v-internal-name = İç ad
viewer-info-exe-v-copyright = Telif hakkı
viewer-info-exe-v-comments = Yorumlar
viewer-info-exe-v-fixed = Sürüm numarası
viewer-info-exe-sections = Bölümler ({ $count })
viewer-info-exe-segments = Kesimler ({ $count })
viewer-info-exe-section-line = Dosyada { $size } · bellekte { $vsize } · { $flags } · entropi { $entropy }
viewer-info-exe-imports = İçe aktarılanlar
viewer-info-exe-imports-title = İçe aktarılanlar: { $libs } kitaplıktan { $count }
viewer-info-exe-ordinal = Sıra no. { $n }
viewer-info-exe-exports-title = Dışa aktarılanlar ({ $count })
viewer-info-exe-libraries = Kitaplıklar
viewer-info-exe-libraries-title = Bağlı kitaplıklar ({ $count })
viewer-info-exe-symbols-imported = İçe aktarılan semboller ({ $count })
viewer-info-exe-load-commands = Yükleme komutları ({ $count })
viewer-info-exe-arch-line = { $offset } konumunda { $size }
viewer-info-exe-arch-unreadable = Bu evrensel ikili dosyanın { $arch } bölümü okunamadı.
