//! Les fichiers dont le contenu est resté chez un service (iCloud, Dropbox, OneDrive…). Le Mac en
//! montre la taille, et les télécharge dès qu'on les ouvre, ou qu'on liste leur dossier : sur un dossier
//! de 40 Go dont 38 sont ailleurs, une passe les rapatrierait. Fouine ne les ouvre jamais, et le
//! demande aussi au noyau : un oubli de sa part échoue au lieu de télécharger.
use std::fs::Metadata;

/// Le noyau dit que ce fichier, ou ce dossier, n'a pas son contenu ici.
pub fn is_dataless(m: &Metadata) -> bool {
    #[cfg(target_os = "macos")]
    { std::os::macos::fs::MetadataExt::st_flags(m) & SF_DATALESS != 0 }
    #[cfg(not(target_os = "macos"))]
    { let _ = m; false }
}

/// Compressé par le système de fichiers : un petit contenu tient alors sans aucun bloc.
pub fn is_compressed(m: &Metadata) -> bool {
    #[cfg(target_os = "macos")]
    { std::os::macos::fs::MetadataExt::st_flags(m) & libc::UF_COMPRESSED != 0 }
    #[cfg(not(target_os = "macos"))]
    { let _ = m; false }
}

#[cfg(target_os = "macos")]
const SF_DATALESS: u32 = 0x4000_0000;
#[cfg(target_os = "macos")]
mod policy {
    unsafe extern "C" {
        pub fn setiopolicy_np(kind: i32, scope: i32, policy: i32) -> i32;
        pub fn getiopolicy_np(kind: i32, scope: i32) -> i32;
    }
    // <sys/resource.h>
    pub const MATERIALIZE: i32 = 3;
    pub const PROCESS: i32 = 0;
    pub const THREAD: i32 = 1;
    pub const OFF: i32 = 1;
}

/// Tant qu'il vit, ce fil ne télécharge rien : ouvrir un tel fichier échoue (`EDEADLK`).
pub struct LocalOnly {
    #[cfg(target_os = "macos")]
    before: i32,
    /// Le réglage est celui d'un fil : le garde ne change pas de fil.
    _here: std::marker::PhantomData<*const ()>,
}

impl LocalOnly {
    pub fn thread() -> Self {
        Self {
            // SAFETY: trois entiers, aucun pointeur.
            #[cfg(target_os = "macos")]
            before: unsafe {
                let before = policy::getiopolicy_np(policy::MATERIALIZE, policy::THREAD);
                policy::setiopolicy_np(policy::MATERIALIZE, policy::THREAD, policy::OFF);
                before.max(0)
            },
            _here: std::marker::PhantomData,
        }
    }

    /// Pour tout le processus et les outils qu'il lancera, sans retour : un lecteur.
    pub fn process() {
        // SAFETY: trois entiers, aucun pointeur.
        #[cfg(target_os = "macos")]
        unsafe { policy::setiopolicy_np(policy::MATERIALIZE, policy::PROCESS, policy::OFF); }
    }
}

impl Drop for LocalOnly {
    fn drop(&mut self) {
        // SAFETY: trois entiers, aucun pointeur.
        #[cfg(target_os = "macos")]
        unsafe { policy::setiopolicy_np(policy::MATERIALIZE, policy::THREAD, self.before); }
    }
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;
    /// Un vrai fichier resté dans un nuage ne se fabrique pas : seul un fournisseur peut en poser la marque.
    #[test]
    fn le_garde_se_pose_et_se_retire() {
        let now = || unsafe { policy::getiopolicy_np(policy::MATERIALIZE, policy::THREAD) };
        let before = now();
        {
            let _outer = LocalOnly::thread();
            { let _inner = LocalOnly::thread(); assert_eq!(now(), policy::OFF); }
            assert_eq!(now(), policy::OFF, "un garde imbriqué ne lève pas le premier");
        }
        assert_eq!(now(), before);
        // Un fil d'arrière-plan le reste : le réglage des disques, voisin de celui-ci, lui ôtait sa classe.
        std::thread::spawn(|| unsafe {
            let class = || { let (mut c, mut p) = (libc::qos_class_t::QOS_CLASS_DEFAULT, 0); libc::pthread_get_qos_class_np(libc::pthread_self(), &mut c, &mut p); c as u32 };
            libc::pthread_set_qos_class_self_np(libc::qos_class_t::QOS_CLASS_BACKGROUND, 0);
            let _local = LocalOnly::thread();
            assert_eq!(class(), libc::qos_class_t::QOS_CLASS_BACKGROUND as u32);
        }).join().unwrap();
        assert!(!is_dataless(&std::fs::metadata("/etc/hosts").unwrap()));
    }
}
