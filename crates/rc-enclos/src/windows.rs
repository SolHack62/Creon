//! Objet de travail Windows : seul fichier du projet où `unsafe` est permis.
//!
//! Règles de ce fichier : un appel Win32 par bloc `unsafe`, chaque bloc justifié, chaque code de retour contrôlé,
//! chaque poignée tenue par [`Poignee`] qui la ferme à la destruction, y compris quand la construction échoue en
//! chemin.
#![allow(unsafe_code)]

use std::io;
use std::os::windows::io::AsRawHandle;
use std::process::Child;
use std::ptr;

use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE, WAIT_TIMEOUT};
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JobObjectAssociateCompletionPortInformation,
    JobObjectExtendedLimitInformation, QueryInformationJobObject, SetInformationJobObject, JOBOBJECTINFOCLASS,
    JOBOBJECT_ASSOCIATE_COMPLETION_PORT, JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JOB_OBJECT_LIMIT_JOB_MEMORY,
    JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
};
use windows_sys::Win32::System::IO::{CreateIoCompletionPort, GetQueuedCompletionStatus, OVERLAPPED};

/// Message du travail : un processus a voulu dépasser sa propre limite de mémoire (winnt.h).
const MESSAGE_LIMITE_DU_PROCESSUS: u32 = 9;
/// Message du travail : un processus a voulu dépasser la limite de mémoire du travail (winnt.h).
const MESSAGE_LIMITE_DU_TRAVAIL: u32 = 10;

/// Poignée Win32 non nulle, fermée à la destruction.
#[derive(Debug)]
struct Poignee(HANDLE);

impl Poignee {
    /// Tient la poignée rendue par une création ; une poignée nulle est l'échec de cette création.
    fn tenir(poignee: HANDLE) -> io::Result<Self> {
        if poignee.is_null() {
            Err(io::Error::last_os_error())
        } else {
            Ok(Self(poignee))
        }
    }
}

impl Drop for Poignee {
    fn drop(&mut self) {
        // SAFETY: la poignée est non nulle, vient d'une création réussie, n'est fermée nulle part ailleurs et
        // n'est plus utilisée après la destruction. Un échec de fermeture ne peut pas être rattrapé ici.
        let _ferme = unsafe { CloseHandle(self.0) };
    }
}

/// Erreur du dernier appel Win32 quand son code de retour est nul.
fn controler(retour: i32) -> io::Result<()> {
    if retour == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

/// Plafond de mémoire engagée pour les processus enfermés, tous ensemble.
///
/// À la destruction, les processus encore enfermés sont arrêtés par le système et les deux poignées sont fermées.
#[derive(Debug)]
pub struct Plafond {
    // Ordre des champs : le travail est fermé avant le port auquel il envoie ses messages
    travail: Poignee,
    port: Poignee,
    depassee: bool,
}

impl Plafond {
    /// Crée un plafond de `memoire_max` octets de mémoire engagée. Zéro, ou une valeur hors de l'espace
    /// d'adressage, est refusé.
    pub fn nouveau(memoire_max: u64) -> io::Result<Self> {
        let limite = usize::try_from(memoire_max)
            .ok()
            .filter(|octets| *octets > 0)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "plafond mémoire nul ou trop grand"))?;
        // SAFETY: deux pointeurs nuls sont permis : attributs de sécurité par défaut, travail sans nom.
        let travail = Poignee::tenir(unsafe { CreateJobObjectW(ptr::null(), ptr::null()) })?;
        // SAFETY: `INVALID_HANDLE_VALUE` avec un port existant nul demande un port neuf, lié à aucun fichier.
        let port = Poignee::tenir(unsafe { CreateIoCompletionPort(INVALID_HANDLE_VALUE, ptr::null_mut(), 0, 1) })?;

        let mut limites = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limites.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_JOB_MEMORY | JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        limites.JobMemoryLimit = limite;
        regler(&travail, JobObjectExtendedLimitInformation, &limites)?;

        let association =
            JOBOBJECT_ASSOCIATE_COMPLETION_PORT { CompletionKey: ptr::null_mut(), CompletionPort: port.0 };
        regler(&travail, JobObjectAssociateCompletionPortInformation, &association)?;
        Ok(Self { travail, port, depassee: false })
    }

    /// Enferme le processus `enfant` : la mémoire qu'il engage à partir de maintenant compte dans le plafond, et
    /// ses propres sous-processus y sont enfermés avec lui.
    pub fn enfermer(&self, enfant: &Child) -> io::Result<()> {
        // SAFETY: les deux poignées sont valides pendant l'appel : celle du travail est tenue par `self`, celle
        // du processus par `enfant`, emprunté. Aucune n'est gardée par le système au-delà de l'appel.
        controler(unsafe { AssignProcessToJobObject(self.travail.0, enfant.as_raw_handle()) })
    }

    /// Plus grande quantité de mémoire engagée au même moment par les processus enfermés, en octets, depuis la
    /// création ; elle reste lisible après leur fin.
    pub fn memoire_pic(&self) -> io::Result<u64> {
        let mut limites = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        let taille = taille_de::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>()?;
        let reception = ptr::from_mut(&mut limites).cast();
        // SAFETY: `reception` désigne `limites`, vivante pendant l'appel, du type que cette classe remplit, et
        // `taille` est sa taille exacte ; la longueur rendue n'est pas demandée (pointeur nul permis).
        controler(unsafe {
            QueryInformationJobObject(
                self.travail.0,
                JobObjectExtendedLimitInformation,
                reception,
                taille,
                ptr::null_mut(),
            )
        })?;
        Ok(u64::try_from(limites.PeakJobMemoryUsed).unwrap_or(u64::MAX))
    }

    /// Vrai si un processus enfermé a voulu engager plus de mémoire que le plafond, à un moment quelconque depuis
    /// la création. Le système refuse alors la mémoire demandée ; le processus s'arrête le plus souvent de
    /// lui-même, ce que cet appel ne dit pas.
    pub fn memoire_depassee(&mut self) -> io::Result<bool> {
        loop {
            let (mut message, mut cle) = (0u32, 0usize);
            let mut recouvrement: *mut OVERLAPPED = ptr::null_mut();
            // SAFETY: le port est tenu par `self` ; les trois pointeurs désignent des variables locales vivantes
            // et du bon type ; le délai nul rend la main tout de suite quand aucun message n'attend.
            let retour =
                unsafe { GetQueuedCompletionStatus(self.port.0, &mut message, &mut cle, &mut recouvrement, 0) };
            if retour == 0 {
                let erreur = io::Error::last_os_error();
                // Plus aucun message en attente : fin normale de la lecture du port
                let vide = i32::try_from(WAIT_TIMEOUT).ok();
                return if erreur.raw_os_error() == vide { Ok(self.depassee) } else { Err(erreur) };
            }
            // Pour un message de travail, le premier champ porte le numéro du message
            if message == MESSAGE_LIMITE_DU_TRAVAIL || message == MESSAGE_LIMITE_DU_PROCESSUS {
                self.depassee = true;
            }
        }
    }
}

/// Taille de `T` dans le type que Win32 attend.
fn taille_de<T>() -> io::Result<u32> {
    u32::try_from(size_of::<T>()).map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "structure trop grande"))
}

/// Applique au travail le réglage `valeur` de la classe `classe`.
fn regler<T>(travail: &Poignee, classe: JOBOBJECTINFOCLASS, valeur: &T) -> io::Result<()> {
    let taille = taille_de::<T>()?;
    // SAFETY: le pointeur désigne `valeur`, vivante pendant l'appel, et `taille` est sa taille exacte ; les deux
    // appelants passent la structure que la classe attend ; le système la copie et ne garde pas le pointeur.
    controler(unsafe { SetInformationJobObject(travail.0, classe, ptr::from_ref(valeur).cast(), taille) })
}
