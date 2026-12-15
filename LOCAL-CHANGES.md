# Perubahan lokal RTX 4050 — NullMoth 3.1

Diperiksa 15 Desember 2026 (WIB). Fork riset pribadi klob0t.

Branch utama: `local/3.1-tail-guard`.

- Translator Cycles lokal, scratch/staging, storage16 offsets, dan tail_guard.
- Plugin HighDelay rounds 1–3b, perbaikan IOSurface VP9, dan pasangan dispatch tail_guard.
- Rekonstruksi translator dari basis lokal `245052a6` + checkpoint pre-ptricmp 8 Desember; file tambahan dicocokkan dengan snapshot scratch/storage/tail_guard yang disimpan.
- Plugin mempertahankan riwayat sampai `f120e9d7`.
- Historis §167: cube RTX 4050 64×64/4 sampel pixel-identik; warm path tracing 0,22–0,23 s, total 18,7 s. Cold compile masih mahal; parity Windows/OptiX belum diukur.

## Branch lain

| Branch | Isi dan batas verifikasi |
| --- | --- |
| `local/3.1-wip` | Snapshot translator terbaru, termasuk arrayinit_index SolidCraft. Offline lulus menurut §177; viewport live belum diuji. |
| `archive/3.0-local` | Snapshot perubahan translator 3.0 lama. Jangan dipakai sebagai installer 3.1. |
| `archive/3.2-port-wip` | Port percobaan translator 3.2; bukan versi live terverifikasi. |
| `experiment/nvk-local` | Patch NVK/NAK lokal dan riwayat tuning compiler. Hardware RT belum terbukti. |
| `main` | Snapshot upstream saat fork dibuat; tidak ditimpa perubahan lokal. |

Hasil historis dan rollback asli ada di proyek lokal `Hackintosh/graphics/`. Fork berisi perubahan sumber driver; dump GPU/Windows, shader tangkapan, binary hasil build, cache, recovery, EFI dan konfigurasi mesin tidak dipublikasikan. Harness investigasi terpisah tetap di proyek lokal; ini bukan arsip seluruh isi folder investigasi.

Tidak ada build, instalasi, reboot, atau uji GPU baru saat mengarsipkan sumber ini. Hasil uji di bawah berasal dari work log historis. Snapshot sumber gabungan ini belum dibangun ulang.

Lisensi dan Required Notice upstream tetap berlaku. Port HighDelay mempertahankan commit asal. Tidak ada PR atau issue upstream yang dibuat.
