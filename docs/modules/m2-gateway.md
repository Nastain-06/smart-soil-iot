# Planning Module — Modul 2: IoT Communication, Edge Processing, and User Management

Dokumen ini merangkum seluruh fungsi murni (*Pure Functions*) dan fungsi berefek samping (*Side-Effect Functions*) pada Modul 2 (`m2_gateway`).

## 1. Tabel Fungsi Murni (Pure Core)

| Modul | Fungsi | Signature | Konsep FP & Deskripsi |
|-------|--------|-----------|-----------------------|
| `anomaly` | `check_interval` | `fn(u64, u64, u64) -> bool` | **Pure Function**: Mengecek apakah jadwal sampling perangkat sudah tercapai (`HTTP 429` rate limit). |
| `anomaly` | `classify_moisture` / `temperature` / `ph` / `ec` | `fn(f32) -> SensorStatus` | **Pure Function**: Mengklasifikasikan 4 parameter sensor tanah gambut sesuai spesifikasi RAB Modul 1. |
| `anomaly` | `evaluate_with_rules` | `fn(&RawReading, &[RuleFn]) -> Vec<String>` | **Higher-Order Function**: Menerima slice fungsi aturan (`RuleFn`) dan mengevaluasinya dengan `filter_map`. |
| `anomaly` | `should_trigger_buzzer` | `fn(QualityFlag) -> bool` | **Pure Predicate**: Mengaktifkan sinyal alarm buzzer 5V jika kualitas pembacaan sensor `Bad`. |
| `anomaly` | `validate_and_transform` | `fn(&RawReading, &PlotMeta) -> Result<SoilReading, String>` | **Function Composition (`.and_then`)**: Memvalidasi data mentah lalu mentransformasikannya menjadi `SoilReading` untuk Modul 3. |
| `retry` | `should_retry` | `fn(Option<u16>) -> bool` | **Pure Pattern Matching**: Menentukan apakah kode HTTP perlu dicoba ulang. |
| `retry` | `hitung_backoff_ms` | `fn(u32, u64) -> u64` | **Pure Recursion**: Menghitung jeda waktu *exponential backoff* secara rekursif (500ms -> 1000ms -> 2000ms). |
| `retry` | `rencanakan_jadwal_retry` | `fn(u32, u64) -> Vec<u64>` | **HOF + Rekursi**: Menyusun daftar jadwal tunggu retry secara deklaratif. |
| `retry` | `parse_mqtt_topic` | `fn(&str) -> Result<String, String>` | **Pure Parser**: Memvalidasi dan mengekstrak `device_id` dari topik MQTT `smart-soil/v1/{device_id}/telemetry`. |
| `retry` | `enqueue_after_retry_exhausted` | `fn(&[BufferedItem], RawReading, &str, u32, u64) -> Vec<BufferedItem>` | **Immutability**: Menambahkan pembacaan ke antrean offline setelah percobaan retry habis tanpa mengubah slice asli. |
| `retry` | `take_reconnect_batch` | `fn(&[BufferedItem], usize) -> (Vec<BufferedItem>, Vec<BufferedItem>)` | **Immutability**: Memisahkan batch antrean offline yang siap di-upload saat koneksi pulih. |
| `device` | `Device::provision` | `fn(&str, &str, &str, u64) -> Result<Device, String>` | **Pure Provisioning**: Mendaftarkan perangkat baru beserta konfigurasi interval awal dan `device_token` unik. |
| `device` | `buat_token_perangkat_murni` | `fn(&str) -> String` | **Pure Function**: Menghasilkan token identifikasi perangkat deterministik (`devtok-*`). |
| `device` | `Registry::registrasi_murni` / `ubah_interval_murni` / `hapus_murni` | `fn(&self, ...) -> Result<Registry, String>` | **Immutability & HOF**: Menghasilkan `Registry` baru menggunakan `.map()`, `.filter()`, dan `.chain()` tanpa mutasi `&mut`. |
| `user` | `verifikasi_login` | `fn(&[User], &str, &str) -> Result<&User, String>` | **Pure Authentication**: Memverifikasi kredensial username dan password pengguna. |
| `user` | `tambah_user_murni` / `ubah_role_murni` / `hapus_user_murni` | `fn(&[User], ...) -> Result<Vec<User>, String>` | **Immutability & HOF**: Mengelola akun pengguna dan peran RBAC tanpa mengubah state lama. |
| `user` | `Kepemilikan::tetapkan_lengkap_murni` / `ubah_pemilik_murni` | `fn(&self, ...) -> ...` | **Immutability**: Memetakan dan memindahkan kepemilikan `device_id` ke `username` dan `PlotMeta`. |
| `rbac` | `validasi_akses` | `fn(&Role, &Aksi) -> bool` | **Pure Pattern Matching**: Matriks RBAC (`Admin`, `Operator`, `Viewer` terhadap `Baca`, `Kontrol`, `Hapus`, `Registrasi`, `KelolaUser`). |
| `rbac` | `boleh_lihat_perangkat` / `boleh_lihat_reading` | `fn(&Role, &str, ...) -> bool` | **Pure Predicate (Data Isolation)**: Memastikan `Operator` (Petani) hanya melihat perangkat dan pembacaan lahan miliknya sendiri. |
| `rbac` | `parse_basic_auth` / `parse_bearer_token` | `fn(&str) -> Option<...>` | **Pure Parser**: Mengekstrak kredensial dari header HTTP `Authorization: Basic` dan `Bearer`. |
| `rbac` | `otorisasi_aksi_perangkat` | `fn(&str, &Role, &Aksi, &str, &Kepemilikan) -> Result<String, String>` | **Pure Composition**: Menggabungkan validasi RBAC dengan verifikasi kepemilikan perangkat. |
| `pipeline` | `process_sensor_event_with_protocol_pure` | `fn(&GatewaySnapshot, RawReading, &str) -> (GatewaySnapshot, PipelineOutcome)` | **Pure State Transition**: Menjalankan seluruh alur Modul 2 (HTTP & MQTT) tanpa efek samping. |
| `pipeline` | `flush_offline_buffer_pure` | `fn(&GatewaySnapshot) -> (GatewaySnapshot, Vec<PipelineOutcome>)` | **Higher-Order Fold**: Mengirimkan seluruh isi *Offline Buffer* menggunakan `.fold()` saat kembali *Online*. |

## 2. Matriks Hak Akses (RBAC) & Isolasi Data

| Role | Baca Data | Kontrol (Ubah Interval Sampling) | Provisioning / Hapus Perangkat | Kelola Pengguna & Peran |
|------|-----------|----------------------------------|--------------------------------|-------------------------|
| **Admin** | ✅ Semua Alat & Petak | ✅ Semua Alat | ✅ Semua Alat | ✅ Diizinkan |
| **Operator (Petani)** | ✅ Hanya Alat & Petak Miliknya Sendiri | ✅ Hanya Alat Miliknya Sendiri | ❌ Ditolak | ❌ Ditolak |
| **Viewer (Peneliti)** | ✅ Semua Alat & Petak (Read-Only) | ❌ Ditolak | ❌ Ditolak | ❌ Ditolak |
