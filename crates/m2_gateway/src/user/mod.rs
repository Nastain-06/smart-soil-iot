//! Modul manajemen pengguna, autentikasi, peran (role), dan pemetaan kepemilikan perangkat.

pub mod model;

pub use model::{
    hapus_user_murni, sinkron_perangkat_user_murni, tambah_user_murni, ubah_role_murni,
    verifikasi_login, Kepemilikan, User,
};
