# QA Ledger — textdraw-streamer (plugin ke-51)

Upstream: nexquery/samp-textdraw-streamer, Apache-2.0, v2.0.4
(94 native Dynamic* + 3 forward) + API lama v1.6.2 (44 native
PText*/YSF + 3 forward; .inc v1.6.2 byte-identik dengan yang
dipakai gamemode Nexora Farhan). Total 138 native .inc +
`TDLogger__` internal upstream = 139 terdaftar, 6 forward.

## Perilaku (dari source upstream, ditulis ulang Rust)

- Id dynamic mulai 1, slot bebas terkecil dipakai ulang, tanpa
  batas jumlah dynamic (global maupun per-pemain).
- Materialisasi ke textdraw asli hanya saat Show; Hide terakhir
  menghancurkan textdraw asli (slot pool 2048 global / 256
  per-pemain bebas lagi). Setter mengubah data tersimpan +
  meneruskan ke core bila termaterialisasi. SetPos = hancur +
  materialisasi ulang + show ulang penonton.
- Properti default sentinel upstream (-2 warna, shadow 2, font 1,
  alignment 1, proportional 1, zoom 1.0) tidak diteruskan saat
  materialisasi, persis Reload upstream.
- Disconnect (event ABI minor 2): pool per-pemain dibersihkan,
  visibilitas global dilepas, textdraw asli global tanpa penonton
  dihancurkan. Connect sebelum callback script, disconnect
  sesudahnya.
- Klik (RPC 83, event ABI minor 2): id asli dipetakan ke id
  dynamic; forward OnClickDynamicTextDraw /
  OnClickDynamicPlayerTextDraw + alias lama
  ClickDynamicPlayerTextdraw / OnPlayerClickDynamicTextdraw /
  OnDynamicPlayerTextdrawClicked; ESC (0xFFFF) ->
  OnCancelDynamicTextDraw + OnClickDynamicTextDraw(INVALID).
- Data: extra/int data map per textdraw, float data, array data
  (Set/Get/Clear), TotalCreate per-pemain, GetSize, GetRealID.
- Format variadic Create/SetString: %d %i %f %x %X %b %c %s %%
  lebar/presisi dasar, %s dari snapshot variadic host.

## QA

- Unit test engine (mock core pool 2048/256 persis):
  3000 dynamic global dibuat tanpa materialisasi; show 2048
  memenuhi pool asli, ke-2049 gagal, hide satu -> bisa lagi;
  destroy membebaskan id dynamic untuk dipakai ulang.
  400 dynamic per-pemain; show 256 memenuhi pool, ke-257 gagal
  sampai hide; setter termaterialisasi diteruskan ke core;
  klik memetakan real->dynamic; disconnect membersihkan pool +
  visibilitas global; show sesudah disconnect ditolak.
  Tabel 139 native unik, signature valid, semua beraksi.
  Format + dekode snapshot packed/unpacked.
- Gate Nexora: lihat docs/benchmark-gamemode-farhan.md
  (init .amx legacy + pawncc-rs, 11/11 plugin config ada
  padanan Rust, td_first/td_last 1296/1395, checksum identik).

## Deviasi / BELUM TERBUKTI

- `DynamicTextDrawShowForAll`: daftar visible ditambah semua
  pemain terhubung (upstream bug: tidak ditambah bila sudah
  visible untuk seseorang).
- 20 nama getter API lama sama dengan native YSF; plugin yang
  termuat duluan menang (di binary all-features YSF duluan,
  getter itu melayani textdraw core, bukan dynamic).
- Visual pemain nyata (client asli) BELUM TERBUKTI.
- Log file/line upstream (TDS_Enable_Log) tidak direplikasi;
  argumen file/line diterima dan diabaikan.
