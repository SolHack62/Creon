//! Plafond mémoire d'un sous-processus.
//!
//! Un [`Plafond`] borne la mémoire engagée par les processus qu'on y enferme, et dit après coup si la borne a été
//! atteinte. Sous Windows, c'est un objet de travail (Job Object) : limite sur la mémoire engagée de tout le
//! travail, arrêt des processus enfermés à la fermeture, et notification de dépassement lue sur un port de fin
//! d'entrée-sortie.
//!
//! C'est la seule crate du projet qui contient du code `unsafe`, et il tient dans le seul fichier
//! `src/windows.rs` : appels Win32 dont chaque code de retour est contrôlé, poignées fermées à la destruction.
//!
//! Hors de Windows, aucun plafond n'est appliqué : [`Plafond::nouveau`] rend une erreur, pour qu'aucun appelant
//! ne croie la mémoire bornée alors qu'elle ne l'est pas.

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::Plafond;

#[cfg(not(windows))]
mod ailleurs {
    use std::io;
    use std::process::Child;

    /// Plafond mémoire : non pris en charge sur ce système.
    #[derive(Debug)]
    pub struct Plafond(());

    impl Plafond {
        /// Rend toujours une erreur : aucun plafond n'est appliqué hors de Windows.
        pub fn nouveau(_memoire_max: u64) -> io::Result<Self> {
            Err(io::Error::new(io::ErrorKind::Unsupported, "plafond mémoire non pris en charge sur ce système"))
        }

        /// Sans objet : aucun plafond ne peut être construit.
        pub fn enfermer(&self, _enfant: &Child) -> io::Result<()> {
            Ok(())
        }

        /// Sans objet : aucun plafond ne peut être construit.
        pub fn memoire_pic(&self) -> io::Result<u64> {
            Ok(0)
        }

        /// Sans objet : aucun plafond ne peut être construit.
        pub fn memoire_depassee(&mut self) -> io::Result<bool> {
            Ok(false)
        }
    }
}
#[cfg(not(windows))]
pub use ailleurs::Plafond;
