# MintDeck – Phase 0 Development Environment Report

**Document:** `docs/PHASE_0_ENVIRONMENT_REPORT.md`  
**Project:** MintDeck  
**Phase:** Phase 0 – Development Environment Setup & Validation  
**Date:** 2026-11-25  
**Target Stack:** Linux Mint 22.3 (Ubuntu 24.04 Noble) + Tauri v2 + Rust Stable (`.deb` target)

---

## 1. İşlem Öncesi Sistem Durumu

| Bileşen | İşlem Öncesi Durum | Sonuç |
|---|---|---|
| İşletim Sistemi | Linux Mint 22.3 (`zena`), Ubuntu `noble` (24.04) tabanı | **PASS** |
| CPU Mimarisi | `x86_64` | **PASS** |
| Masaüstü / Oturum | `X-Cinnamon`, `x11` | **PASS** |
| Mevcut `rustc` / `cargo` | `/usr/bin/rustc 1.75.0`, `/usr/bin/cargo 1.75.0` (sistem paketi) | **FAIL** (Tauri v2 MSRV için eski) |
| `rustup` | Kurulu değil | **FAIL** |
| `build-essential` / linker (`cc`, `gcc`, `ld`) | Kurulu (`build-essential 12.10ubuntu1`) | **PASS** |
| `curl`, `wget`, `file` | Kurulu (`curl 8.5.0`, `wget 1.21.4`, `file 5.45`) | **PASS** |
| `libssl-dev` (OpenSSL) | Kurulu (`3.0.13-0ubuntu3.16`, `pkg-config`: `3.0.13`) | **PASS** |
| `libwebkit2gtk-4.1-dev` | Kurulu değil | **FAIL** |
| `libxdo-dev` | Kurulu değil | **FAIL** |
| `libayatana-appindicator3-dev` | Kurulu değil | **FAIL** |
| `librsvg2-dev` | Kurulu değil | **FAIL** |

---

## 2. Kurulan Rust ve `rustup` Sürümleri

Resmi `rustup` kurulum betiği (`https://sh.rustup.rs`) kullanılarak kullanıcı ortamına (`~/.cargo`, `~/.rustup`) kurulum yapıldı. Sistem paketi olan `/usr/bin/rustc` kaldırılmadı.

| Kontrol | Doğrulanan Değer | Sonuç |
|---|---|---|
| `which rustup` | `/home/enes/.cargo/bin/rustup` | **PASS** |
| `which rustc` (PATH önceliği) | `/home/enes/.cargo/bin/rustc` | **PASS** |
| `which cargo` (PATH önceliği) | `/home/enes/.cargo/bin/cargo` | **PASS** |
| `rustc --version` | `rustc 1.100.0 (0ef1bc386 2026-11-09)` | **PASS** |
| `cargo --version` | `cargo 1.100.0 (3acc79c0c 2026-11-05)` | **PASS** |
| Varsayılan toolchain (`rustup show`) | `stable-x86_64-unknown-linux-gnu (active, default)` | **PASS** |
| Sistem `/usr/bin/rustc` korunması | Kaldırılmadı, korundu | **PASS** |

---

## 3. Kurulan Sistem Bağımlılıkları

Zaten kurulu olan paketler (`build-essential`, `curl`, `wget`, `file`, `libssl-dev`) yeniden kurulmadı. Yalnızca eksik 4 resmi Debian/Ubuntu paketi kuruldu ve `dpkg-query` + `pkg-config` ile doğrulandı:

| Paket / Kütüphane | Kurulum Durumu | Sürüm (`dpkg` / `pkg-config`) | Sonuç |
|---|---|---|---|
| `libwebkit2gtk-4.1-dev` | Yeni kuruldu | `2.52.6-0ubuntu0.24.04.2` (`pkg-config webkit2gtk-4.1`: `2.52.6`) | **PASS** |
| `libxdo-dev` | Yeni kuruldu | `1:3.20160805.1-5build1` | **PASS** |
| `libayatana-appindicator3-dev` | Yeni kuruldu | `0.5.93-1build3` (`pkg-config ayatana-appindicator3-0.1`: `0.5.90`) | **PASS** |
| `librsvg2-dev` | Yeni kuruldu | `2.58.0+dfsg-1ubuntu0.1` (`pkg-config librsvg-2.0`: `2.58.0`) | **PASS** |
| `libssl-dev` | Zaten kuruluydu | `3.0.13-0ubuntu3.16` (`pkg-config openssl`: `3.0.13`) | **PASS** |
| `build-essential` | Zaten kuruluydu | `12.10ubuntu1` | **PASS** |
| `gtk+-3.0` (`pkg-config`) | Bağımlılıkla doğrulandı | `3.24.41` | **PASS** |

---

## 4. Kurulum Sırasında Karşılaşılan Hatalar

1. **`rustup` kurulum uyarısı (beklenen):** Sistemde `/usr/bin/rustc` mevcut olduğu için `rustup` kurucusu uyarı verdi; `-y` bayrağıyla sistem paketine dokunmadan `~/.cargo/bin` altına temiz kurulum tamamlandı.
2. **`sudo apt` etkileşimli parola istemi:** Araç ortamında etkileşimli `sudo` parolası girilemediği için `sudo apt update && sudo apt install -y libwebkit2gtk-4.1-dev libxdo-dev libayatana-appindicator3-dev librsvg2-dev` komutu kullanıcı tarafından doğrudan terminalde çalıştırıldı ve hatasız tamamlandı.
3. **İlk smoke test derlemesinde eksik ikon dosyası:** `tauri::generate_context!()` varsayılan olarak `src-tauri/icons/icon.png` beklediği için ilk derleme `failed to open icon .../icons/icon.png` ile durdu. `/tmp/mintdeck-tauri-smoke-test/src-tauri/icons/icon.png` içine 32x32 RGBA PNG üretildikten sonra derleme sıfır hata ile tamamlandı.

---

## 5. Tauri Minimal Test Sonucu

- **Konum:** `/tmp/mintdeck-tauri-smoke-test` (MintDeck proje klasörünün dışında; otomatik silinmedi).
- **Kapsam:** Tauri `v2.12.7`, Rust `1.100.0`, vanilla HTML/CSS/JS, tek basit pencere (`MintDeck Phase 0 – Tauri v2 Smoke Test`).
- **Genel Sonuç:** **PASS**

---

## 6. Derleme Sonucu

- **Komut:** `/home/enes/.cargo/bin/cargo build --manifest-path /tmp/mintdeck-tauri-smoke-test/src-tauri/Cargo.toml`
- **Sonuç:** **PASS** (`432` bağımlılık — `tauri 2.12.7`, `webkit2gtk 2.0.2`, `tao 0.37.3`, `wry 0.57.4`, `soup3 0.5.0`, `gtk 0.18.2` dahil — sıfır hata ve sıfır uyarı ile `dev` profilinde derlendi).

---

## 7. Uygulama Açılış Sonucu

- **Komut:** `DISPLAY=:0 /tmp/mintdeck-tauri-smoke-test/src-tauri/target/debug/mintdeck-tauri-smoke-test`
- **Gözlem:** Uygulama Linux Mint 22.3 Cinnamon (`X11`, `DISPLAY=:0`) masaüstünde açıldı, 3 saniye boyunca çökmeden aktif kaldı (`PID=15072`) ve `SIGTERM` ile temiz şekilde kapandı.
- **Açılış Testi:** **PASS**
- **Temiz Kapanış Testi:** **PASS**

---

## 8. Eksik veya Doğrulanamayan Maddeler

| Madde | Durum | Açıklama |
|---|---|---|
| `.deb` paketleme (`cargo tauri build --bundles deb`) | **NOT TESTED** | Bu aşamada yalnızca minimal derleme ve açılış doğrulandı; `.deb` paketleme Phase 15 kapsamındadır (`cargo-tauri` CLI veya npm `@tauri-apps/cli` Phase 1'de seçilecek). |
| Sistem tepsisi (`tray-icon` / `libayatana-appindicator3`) çalışma zamanı testi | **NOT TESTED** | Kütüphane (`0.5.90`) doğrulandı; gerçek Cinnamon tepsi menüsü Phase 2'de test edilecektir. |
| Yeni açılan etkileşimli shell'de `~/.cargo/bin` PATH kalıcılığı | **NOT TESTED** | Yeni bir terminal oturumunda `which rustc` çıktısının `/home/enes/.cargo/bin/rustc` döndürdüğü kullanıcı tarafından kontrol edilmelidir (gerekirse `~/.bashrc` içine `. "$HOME/.cargo/env"` eklenir). |
| iOS 9 Safari gerçek cihaz TLS/WSS testi | **NOT TESTED** | Phase 3 kapsamındadır. |

---

## 9. Phase 1'e Geçiş İçin Öneri

- **Öneri:** **Phase 1'e geçiş için ortam HAZIR (GO).**
- Phase 0'ın hem dokümantasyon tutarlılığı hem de hedef ortamda (Linux Mint 22.3 + Tauri v2 + Rust stable 1.100.0 + WebKitGTK 4.1) derleme ve çalıştırma doğrulaması başarıyla tamamlanmıştır.
- Mevcut MintDeck dokümantasyonuna ve proje dizinine (bu rapor dışında) dokunulmamış, hiçbir uygulama kodu yazılmamış ve Phase 1 başlatılmamıştır.
- İsterseniz onayınızla geçici `/tmp/mintdeck-tauri-smoke-test` klasörü temizlenebilir ve **Phase 1 – Application Foundation** planlamasına geçilebilir.
