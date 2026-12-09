<div align="center">

<img src="frontend/desktop/assets/mintdeck-logo.png" alt="MintDeck Logo" width="88" />

# MintDeck

**Linux Mint & Ubuntu için yerel ağ tabanlı, hafif makro kontrol paneli (Stream Deck) ve canlı sistem izleme uygulaması.**  
Rust + Tauri v2 ile geliştirilmiştir; **iPhone 4S / iOS 9 Safari** dahil eski telefon ve tabletlerle sıfır bağımlılıkla çalışır.

<p>
  <img src="https://img.shields.io/badge/Rust-1.80%2B-orange?logo=rust" alt="Rust" />
  <img src="https://img.shields.io/badge/Tauri-v2.10-24C8DB?logo=tauri" alt="Tauri v2" />
  <img src="https://img.shields.io/badge/Linux%20Mint-22.x%20%7C%20Ubuntu%2024.04-87CF3E?logo=linuxmint" alt="Linux Mint" />
  <img src="https://img.shields.io/badge/Transport-HTTP%20%2B%20WebSocket-34d399" alt="WebSocket" />
  <img src="https://img.shields.io/badge/Mobile-ES5%20%2F%20iOS%209%20Safari-lightgrey?logo=safari" alt="ES5 iOS 9 Safari" />
</p>

</div>

---

## Öne Çıkan Özellikler

- **Sabit 4×2 Esnek Izgara ve Buton Boyutlandırma:** Masaüstü düzenleyici ile mobil panel birebir senkronize **4 sütun × 2 satır (maksimum 8 hücre)** koordinat sisteminde çalışır; `col_span` (1–4) ve `row_span` (1–2) ile butonları serbestçe büyütebilirsiniz.
- **Eski Cihaz Desteği (iPhone 4S / iOS 9 Safari):** Mobil kontrol paneli (`frontend/dashboard/`) harici framework olmadan saf **ES5 JavaScript** (`XMLHttpRequest`, `var`, `function()`) ve CSS Grid kullanmayan uyumlu yerleşimle yazılmıştır.
- **Android Tam Ekran & iOS Ana Ekrana Ekle Uyumu:** Android Chrome için piksel tabanlı 4×2 tam ekran yerleşimi, iOS/PWA **Ana Ekrana Ekle** (standalone) modunda otomatik gizlenen tam ekran butonu ve dikey konumda yatay kullanım uyarısı sunar.
- **QR Kod ile Yerel Ağ Eşleştirme & Masaüstü Onayı:** QR kod yalnızca yerel kontrol paneli adresini taşır (jeton veya gizli anahtar içermez). İlk bağlantıda masaüstünden tek tıkla onaylanır; kimlik doğrulama `HMAC-SHA256` ile korunur.
- **Canlı Sistem İzleme ve Grafikler:** CPU, RAM ve GPU verilerini anlık izler; 1 saniyelik halka tamponlu canlı grafikler ve geçmiş görünümü sunar.
- **Linux Uygulama Tarayıcısı & İkon Çözümleme:** Sistemdeki kurulu `.desktop` uygulamalarını otomatik tarar, ikonlarını çözümler ve butonlara tek tıkla atamanızı sağlar.
- **Tamamen Yerel ve Hafif:** Bulut servisi veya ayrı bir veritabanı sunucusu gerektirmez; gömülü Axum HTTP/WS sunucusu ve tek SQLite (WAL) veritabanı ile masaüstü uygulamasının içinde çalışır.

---

## Ekran Görüntüleri

### Masaüstü Uygulaması

<table>
  <tr>
    <td align="center" width="50%">
      <img src="docs/screenshots/desktop-main.png" alt="MintDeck Masaüstü Ana Ekran" width="420" /><br />
      <sub><b>Ana Ekran &amp; MintDeck Rehberi</b> — Çerçevesiz koyu tema ve yüzen karşılama kartı</sub>
    </td>
    <td align="center" width="50%">
      <img src="docs/screenshots/desktop-deck.png" alt="MintDeck 4x2 Deck Düzenleyici" width="420" /><br />
      <sub><b>4×2 Deck Düzenleyici</b> — Sürükle-bırak ızgara ve buton boyutlandırma</sub>
    </td>
  </tr>
  <tr>
    <td align="center" colspan="2">
      <img src="docs/screenshots/desktop-devices.png" alt="MintDeck Cihazlar ve QR Eşleştirme" width="420" /><br />
      <sub><b>Cihazlar &amp; QR Eşleştirme</b> — Yerel ağ QR bağlantısı, onay ve cihaz yönetimi</sub>
    </td>
  </tr>
</table>

### Mobil / Tablet Web Paneli

<table>
  <tr>
    <td align="center" width="50%">
      <img src="docs/screenshots/mobile-connect.png" alt="Mobil Bağlan Ekranı" width="340" /><br />
      <sub><b>Modern Açılış Ekranı</b> — Sade MintDeck başlığı ve tek dokunuşla Bağlan</sub>
    </td>
    <td align="center" width="50%">
      <img src="docs/screenshots/mobile-deck.png" alt="Mobil 4x2 Kontrol Paneli" width="340" /><br />
      <sub><b>4×2 Kontrol Paneli</b> — Kaydırmasız (no-scroll) tam ekran makro ızgarası</sub>
    </td>
  </tr>
</table>

---

## Teknoloji Yığını & Mimari

MintDeck, tek süreç içinde çalışan **modüler monolit** mimariye sahiptir:

| Katman | Teknoloji |
|---|---|
| **Masaüstü Çekirdeği** | Rust (Edition 2021, `1.80+`), Tauri v2 (`2.10.0`, WebKitGTK 4.1, sistem tepsisi) |
| **Gömülü Yerel Sunucu** | Axum `0.8`, Tokio `1.44` (HTTP REST + WebSocket, varsayılan port `8765`) |
| **Veritabanı** | SQLite (`rusqlite 0.32`, bundled, WAL modu, sürüm yönetimli migration'lar) |
| **Güvenlik & QR** | `qrcode` (SVG), `hmac`, `sha2`, `subtle`, `getrandom`, `zeroize` |
| **Masaüstü Arayüzü** | Saf HTML, CSS, JavaScript (`frontend/desktop/`, Tauri IPC) |
| **Mobil Web Paneli** | Saf ES5 HTML, CSS, JavaScript (`frontend/dashboard/`, iOS 9 Safari uyumlu) |

---

## Kurulum ve Çalıştırma

### 1. Sistem Gereksinimleri (Linux Mint 22.x / Ubuntu 24.04 LTS)

Tauri v2 (WebKitGTK 4.1) için gerekli sistem paketlerini kurun:

```bash
sudo apt update
sudo apt install -y \
  build-essential \
  curl \
  wget \
  file \
  libssl-dev \
  libgtk-3-dev \
  libwebkit2gtk-4.1-dev \
  libayatana-appindicator3-dev \
  librsvg2-dev
```

Rust ve Tauri CLI kurulu değilse:

```bash
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
cargo install tauri-cli --version "^2"
```

### 2. Projeyi Klonlama ve Geliştirme Modunda Çalıştırma

```bash
git clone https://github.com/Furk4n3nes/MintDeck.git
cd MintDeck
cd src-tauri && cargo tauri dev
```

### 3. Üretim Derlemesi (Build)

```bash
cd src-tauri && cargo tauri build
```

### 4. Güvenlik Duvarı (UFW) Notu

Bilgisayarınızda UFW aktifse, telefon veya tabletinizin yerel ağdan MintDeck sunucusuna ulaşabilmesi için `8765` portuna izin verin:

```bash
sudo ufw allow 8765/tcp
```

---

## Kullanım & Ağ İpuçları

- **Aynı Wi-Fi Ağı:** Bilgisayarınız ve telefon/tabletiniz aynı yerel Wi-Fi ağına bağlı olmalıdır. Modemde *Misafir Wi-Fi* veya *AP İzolasyonu (Client Isolation)* açıksa cihazlar birbirini göremez.
- **Eşleştirme Akışı:** Masaüstü uygulamasındaki **Cihazlar** sekmesinden QR kodu taratın (veya adresi tarayıcıya yazın), telefondan **Bağlan** butonuna basın ve masaüstü ekranında beliren isteği **Onayla** ile kabul edin.
- **iPhone 4S / iOS 9 Safari Tam Ekran İpucu:** iOS Safari standart Fullscreen API'yi desteklemediği için Safari paylaş menüsünden **"Ana Ekrana Ekle"** seçeneğini kullanarak MintDeck'i adres çubuğu olmadan tam ekran çalıştırabilirsiniz.

---

## Proje Dizin Yapısı

```text
MintDeck/
├── README.md
├── frontend/
│   ├── desktop/            # Tauri masaüstü arayüzü (Vanilla HTML/CSS/JS)
│   │   ├── index.html
│   │   ├── css/main.css
│   │   ├── js/app.js
│   │   └── js/charts.js
│   └── dashboard/          # Mobil/tablet web paneli (Saf ES5 / iOS 9 Safari)
│       ├── index.html
│       └── js/charts.js
├── src-tauri/              # Rust + Tauri v2 arka ucu
│   ├── Cargo.toml
│   ├── tauri.conf.json
│   ├── src/
│   │   ├── app/            # Tauri IPC komutları
│   │   ├── server/         # Gömülü Axum HTTP + WebSocket sunucusu
│   │   ├── devices/        # QR eşleştirme, HMAC doğrulama, cihaz yönetimi
│   │   ├── monitoring/     # CPU, RAM, GPU izleme ve geçmiş servisi
│   │   ├── actions/        # Makro / uygulama başlatma / medya motoru
│   │   ├── database/       # SQLite (WAL) şema ve repository katmanı
│   │   └── tray/           # Sistem tepsisi entegrasyonu
│   └── tests/              # Birim ve entegrasyon testleri
└── docs/
    └── screenshots/        # README ekran görüntüleri
```
