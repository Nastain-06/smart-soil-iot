// ============================================================================
// FILE: src/user/model.rs
// STATUS: 100% PURE FUNCTIONS & IMMUTABLE DATA STRUCTURES (Bebas Efek Samping)
// TUGAS MODUL 2:
//   - Autentikasi & Pengelolaan Peran Pengguna (User & Role Management)
//   - Pemetaan Hubungan Perangkat dengan Pengguna & Plot Lahan (Device-User Mapping)
// ============================================================================

use crate::contracts::PlotMeta;
use crate::rbac::Role;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// Struktur Pengguna Sistem Smart Soil IoT.
/// Catatan Keamanan: Field `password` memakai `skip_serializing` agar password
/// tidak pernah bocor keluar ke JSON response API.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct User {
    pub username: String,
    pub role: Role,
    pub perangkat: Vec<String>,
    #[serde(default, skip_serializing)]
    pub password: Option<String>,
}

impl User {
    /// Fungsi murni: Membuat data user baru.
    pub fn new(username: &str, role: Role) -> Self {
        Self {
            username: username.trim().to_string(),
            role,
            perangkat: Vec::new(),
            password: None,
        }
    }

    /// Fungsi murni & Immutable: Menetapkan password untuk autentikasi backend.
    pub fn with_password(self, password: &str) -> Self {
        Self {
            password: Some(password.to_string()),
            ..self
        }
    }

    /// Fungsi murni & Immutable: Menghasilkan `User` baru dengan role yang diperbarui.
    pub fn with_role(&self, role_baru: Role) -> Self {
        Self {
            username: self.username.clone(),
            role: role_baru,
            perangkat: self.perangkat.clone(),
            password: self.password.clone(),
        }
    }

    /// Bukti Pemrograman Fungsional (Immutability & Higher-Order Function):
    /// Menambahkan perangkat baru ke akun user menggunakan `.chain()` tanpa mutasi.
    pub fn tambah_perangkat_murni(&self, device_id: &str) -> Self {
        let sudah_ada = self.perangkat.iter().any(|id| id == device_id);
        let perangkat_baru = if sudah_ada {
            self.perangkat.clone()
        } else {
            self.perangkat
                .iter()
                .cloned()
                .chain(std::iter::once(device_id.to_string()))
                .collect()
        };
        Self {
            username: self.username.clone(),
            role: self.role.clone(),
            perangkat: perangkat_baru,
            password: self.password.clone(),
        }
    }

    /// Kompatibilitas method (wrapper mutabel).
    pub fn tambah_perangkat(&mut self, device_id: &str) {
        *self = self.tambah_perangkat_murni(device_id);
    }

    /// Fungsi murni: Mengecek apakah user memiliki perangkat tertentu.
    pub fn memiliki(&self, device_id: &str) -> bool {
        self.perangkat.iter().any(|id| id == device_id)
    }
}

// ============================================================================
// BAGIAN 1: PURE FUNCTIONS - AUTENTIKASI & PENGELOLAAN PENGGUNA / PERAN (RBAC)
// ============================================================================

/// Memverifikasi username & password secara fungsional murni tanpa side-effect.
pub fn verifikasi_login<'a>(
    users: &'a [User],
    username: &str,
    password: &str,
) -> Result<&'a User, String> {
    let clean_user = username.trim();
    users
        .iter()
        .find(|u| u.username == clean_user)
        .and_then(|u| match &u.password {
            Some(p) if p == password => Some(u),
            _ => None,
        })
        .ok_or_else(|| "Username atau password salah".to_string())
}

/// Menambahkan user baru secara immutable menggunakan `.chain()`.
pub fn tambah_user_murni(
    users: &[User],
    username: &str,
    password: &str,
    role: Role,
) -> Result<Vec<User>, String> {
    let clean_name = username.trim();
    if clean_name.is_empty() {
        return Err("Username tidak boleh kosong".to_string());
    }
    if password.trim().len() < 4 {
        return Err("Password minimal 4 karakter".to_string());
    }
    if users.iter().any(|u| u.username == clean_name) {
        return Err(format!("Username '{clean_name}' sudah terdaftar"));
    }

    let user_baru = User::new(clean_name, role).with_password(password.trim());
    Ok(users
        .iter()
        .cloned()
        .chain(std::iter::once(user_baru))
        .collect())
}

/// Mengubah role user secara immutable menggunakan `.map()`, serta mencegah
/// penghapusan Admin terakhir agar sistem tidak terkunci.
pub fn ubah_role_murni(
    users: &[User],
    target_username: &str,
    role_baru: Role,
) -> Result<Vec<User>, String> {
    let target = users
        .iter()
        .find(|u| u.username == target_username)
        .ok_or_else(|| format!("Pengguna '{target_username}' tidak ditemukan"))?;

    let jumlah_admin = users.iter().filter(|u| u.role == Role::Admin).count();
    if target.role == Role::Admin && role_baru != Role::Admin && jumlah_admin <= 1 {
        return Err("Tidak dapat mengubah peran satu-satunya Admin utama".to_string());
    }

    let next_users = users
        .iter()
        .map(|u| {
            if u.username == target_username {
                u.with_role(role_baru.clone())
            } else {
                u.clone()
            }
        })
        .collect();

    Ok(next_users)
}

/// Menghapus pengguna secara immutable menggunakan `.filter()`.
pub fn hapus_user_murni(users: &[User], target_username: &str) -> Result<Vec<User>, String> {
    let target = users
        .iter()
        .find(|u| u.username == target_username)
        .ok_or_else(|| format!("Pengguna '{target_username}' tidak ditemukan"))?;

    let jumlah_admin = users.iter().filter(|u| u.role == Role::Admin).count();
    if target.role == Role::Admin && jumlah_admin <= 1 {
        return Err("Tidak dapat menghapus satu-satunya Admin utama".to_string());
    }

    Ok(users
        .iter()
        .filter(|u| u.username != target_username)
        .cloned()
        .collect())
}

/// Fungsi murni (HOF): Menyinkronkan daftar `perangkat` pada setiap `User` berdasarkan `Kepemilikan`.
pub fn sinkron_perangkat_user_murni(users: &[User], kepemilikan: &Kepemilikan) -> Vec<User> {
    users
        .iter()
        .map(|u| {
            let mut milik = kepemilikan.perangkat_milik(&u.username);
            milik.sort();
            User {
                username: u.username.clone(),
                role: u.role.clone(),
                perangkat: milik,
                password: u.password.clone(),
            }
        })
        .collect()
}

// ============================================================================
// BAGIAN 2: PURE STRUCT - PEMETAAN KEPEMILIKAN PERANGKAT & LAHAN (DEVICE-USER MAPPING)
// ============================================================================

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Kepemilikan {
    mapping: HashMap<String, String>,
    plots: HashMap<String, PlotMeta>,
}

impl Kepemilikan {
    /// Fungsi murni: Membuat data kepemilikan kosong.
    pub fn new() -> Self {
        Self {
            mapping: HashMap::new(),
            plots: HashMap::new(),
        }
    }

    /// Memetakan perangkat baru ke username pemilik dan metadata petak (`PlotMeta`)
    /// secara immutable tanpa mutasi memori lama.
    pub fn tetapkan_lengkap_murni(&self, device_id: &str, username: &str, plot: PlotMeta) -> Self {
        let next_mapping = self
            .mapping
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .chain(std::iter::once((
                device_id.to_string(),
                username.to_string(),
            )))
            .collect();

        let next_plots = self
            .plots
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .chain(std::iter::once((device_id.to_string(), plot)))
            .collect();

        Self {
            mapping: next_mapping,
            plots: next_plots,
        }
    }

    /// Memindahkan kepemilikan perangkat ke pengguna lain secara immutable.
    pub fn ubah_pemilik_murni(&self, device_id: &str, pemilik_baru: &str) -> Result<Self, String> {
        if pemilik_baru.trim().is_empty() {
            return Err("Username pemilik baru tidak boleh kosong".to_string());
        }
        if !self.mapping.contains_key(device_id) {
            return Err(format!("Pemetaan perangkat '{device_id}' tidak ditemukan"));
        }

        let next_mapping = self
            .mapping
            .iter()
            .map(|(k, v)| {
                if k == device_id {
                    (k.clone(), pemilik_baru.trim().to_string())
                } else {
                    (k.clone(), v.clone())
                }
            })
            .collect();

        Ok(Self {
            mapping: next_mapping,
            plots: self.plots.clone(),
        })
    }

    /// Fungsi murni: Menghapus pemetaan pemilik & petak ketika perangkat dihapus oleh Admin.
    pub fn hapus_pemetaan_murni(&self, device_id: &str) -> Self {
        let next_mapping = self
            .mapping
            .iter()
            .filter(|(k, _)| k.as_str() != device_id)
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();

        let next_plots = self
            .plots
            .iter()
            .filter(|(k, _)| k.as_str() != device_id)
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();

        Self {
            mapping: next_mapping,
            plots: next_plots,
        }
    }

    /// Kompatibilitas method (wrapper mutabel).
    pub fn tetapkan(&mut self, device_id: &str, username: &str) {
        self.mapping
            .insert(device_id.to_string(), username.to_string());
    }

    /// Mengambil pemilik sah perangkat untuk validasi otorisasi RBAC.
    pub fn pemilik(&self, device_id: &str) -> Option<&String> {
        self.mapping.get(device_id)
    }

    /// Mengambil PlotMeta untuk digabungkan ke SoilReading Modul 3.
    pub fn plot_of(&self, device_id: &str) -> Option<&PlotMeta> {
        self.plots.get(device_id)
    }

    /// Higher-Order Function: Mencari seluruh ID perangkat milik username tertentu.
    pub fn perangkat_milik(&self, username: &str) -> Vec<String> {
        self.mapping
            .iter()
            .filter(|(_, owner)| owner.as_str() == username)
            .map(|(dev_id, _)| dev_id.clone())
            .collect()
    }
}

impl Default for Kepemilikan {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_user_and_ownership_immutability() {
        let u0 = User::new("petani_budi", Role::Operator);
        let u1 = u0.tambah_perangkat_murni("ESP32-01");
        assert!(!u0.memiliki("ESP32-01"));
        assert!(u1.memiliki("ESP32-01"));

        let plot = PlotMeta {
            plot_id: "PLOT-01".to_string(),
            name: "Lahan Gambut A".to_string(),
            latitude: -2.21,
            longitude: 113.92,
            area_ha: 2.0,
            plant: "nanas".to_string(),
        };
        let k0 = Kepemilikan::new();
        let k1 = k0.tetapkan_lengkap_murni("ESP32-01", "petani_budi", plot);
        assert!(k0.pemilik("ESP32-01").is_none());
        assert_eq!(k1.pemilik("ESP32-01").unwrap(), "petani_budi");
        assert_eq!(k1.plot_of("ESP32-01").unwrap().plant, "nanas");

        let k2 = k1.ubah_pemilik_murni("ESP32-01", "petani_siti").unwrap();
        assert_eq!(k1.pemilik("ESP32-01").unwrap(), "petani_budi");
        assert_eq!(k2.pemilik("ESP32-01").unwrap(), "petani_siti");
    }

    #[test]
    fn test_authentication_and_role_management_pure() {
        let u_admin = User::new("admin_utama", Role::Admin).with_password("admin123");
        let users0 = vec![u_admin];

        let users1 = tambah_user_murni(&users0, "petani_budi", "budi123", Role::Operator).unwrap();
        assert_eq!(users0.len(), 1);
        assert_eq!(users1.len(), 2);

        assert!(verifikasi_login(&users1, "petani_budi", "budi123").is_ok());
        assert!(verifikasi_login(&users1, "petani_budi", "salah").is_err());

        // Ubah role Budi menjadi Viewer secara immutable
        let users2 = ubah_role_murni(&users1, "petani_budi", Role::Viewer).unwrap();
        assert_eq!(users1[1].role, Role::Operator);
        assert_eq!(users2[1].role, Role::Viewer);

        // Proteksi: Admin satu-satunya tidak boleh dihapus
        assert!(hapus_user_murni(&users2, "admin_utama").is_err());
    }
}
