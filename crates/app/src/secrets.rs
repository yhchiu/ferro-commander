//! Passwords, kept by the operating system.

use ferro_vfs::Result;

/// Where passwords are kept. Every call can take long, because the system may
/// ask the user for permission.
pub trait Secrets: Send + Sync {
    fn load(&self, site: u64) -> Result<Option<String>>;
    /// `name` is what the system shows to the user.
    fn save(&self, site: u64, name: &str, secret: &str) -> Result<()>;
    fn remove(&self, site: u64) -> Result<()>;
}

/// The keyring of the desktop, or the credential manager of Windows.
pub struct Keyring;

#[cfg(all(unix, not(target_os = "macos")))]
mod system {
    use super::*;
    use ferro_vfs::{ErrorKind, VfsError};
    use secret_service::{
        EncryptionType, Error,
        blocking::{Collection, SecretService},
    };
    use std::collections::HashMap;

    fn failed(error: Error) -> VfsError {
        let kind = match error {
            Error::Unavailable => ErrorKind::Unsupported,
            Error::Prompt => ErrorKind::Cancelled,
            _ => ErrorKind::Other,
        };
        VfsError::new(kind, error.to_string())
    }

    fn attributes(site: &str) -> HashMap<&str, &str> {
        HashMap::from([("application", "ferro-commander"), ("site", site)])
    }

    fn collection<'a>(service: &'a SecretService<'a>) -> Result<Collection<'a>, Error> {
        let collection = service
            .get_default_collection()
            .or_else(|_| service.get_any_collection())?;
        collection
            .ensure_unlocked()
            .or_else(|_| collection.unlock())?;
        Ok(collection)
    }

    impl Secrets for Keyring {
        fn load(&self, site: u64) -> Result<Option<String>> {
            let site = site.to_string();
            let service = SecretService::connect(EncryptionType::Dh).map_err(failed)?;
            let load = || -> Result<Option<Vec<u8>>, Error> {
                let found = service.search_items(attributes(&site))?;
                for item in &found.locked {
                    item.unlock()?;
                }
                let mut items = found.unlocked.iter().chain(&found.locked);
                items.next().map(|item| item.get_secret()).transpose()
            };
            let secret = load().map_err(failed)?;
            Ok(secret.and_then(|secret| String::from_utf8(secret).ok()))
        }

        fn save(&self, site: u64, name: &str, secret: &str) -> Result<()> {
            let site = site.to_string();
            let service = SecretService::connect(EncryptionType::Dh).map_err(failed)?;
            let collection = collection(&service).map_err(failed)?;
            let attributes = attributes(&site);
            collection
                .create_item(name, attributes, secret.as_bytes(), true, "text/plain")
                .map_err(failed)?;
            Ok(())
        }

        fn remove(&self, site: u64) -> Result<()> {
            let site = site.to_string();
            let service = SecretService::connect(EncryptionType::Dh).map_err(failed)?;
            let found = service.search_items(attributes(&site)).map_err(failed)?;
            for item in found.unlocked.iter().chain(&found.locked) {
                item.delete().map_err(failed)?;
            }
            Ok(())
        }
    }
}

#[cfg(windows)]
mod system {
    use super::*;
    use std::{io, ptr};
    use windows_sys::Win32::{
        Foundation::ERROR_NOT_FOUND,
        Security::Credentials::{
            CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC, CREDENTIALW, CredDeleteW, CredFree,
            CredReadW, CredWriteW,
        },
    };

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain([0]).collect()
    }

    /// Windows takes no more bytes at once. A longer secret is in several pieces, all of
    /// this size but the last.
    const PIECE: usize = 2560;

    fn target(site: u64, piece: usize) -> Vec<u16> {
        wide(&match piece {
            0 => format!("Ferro Commander/{site}"),
            _ => format!("Ferro Commander/{site}/{piece}"),
        })
    }

    /// The error of the last call, or `None` if there was just nothing.
    fn last_error() -> Option<io::Error> {
        let error = io::Error::last_os_error();
        (error.raw_os_error() != Some(ERROR_NOT_FOUND as i32)).then_some(error)
    }

    fn load(target: &[u16]) -> Result<Option<Vec<u8>>> {
        let mut credential: *mut CREDENTIALW = ptr::null_mut();
        // SAFETY: the name ends with a zero, and the result is freed below.
        let success = unsafe { CredReadW(target.as_ptr(), CRED_TYPE_GENERIC, 0, &mut credential) };
        if success == 0 {
            return last_error().map_or(Ok(None), |error| Err(error.into()));
        }
        // SAFETY: the call succeeded, so the pointers and the size are valid.
        unsafe {
            let size = (*credential).CredentialBlobSize as usize;
            let secret = if size == 0 {
                Vec::new()
            } else {
                std::slice::from_raw_parts((*credential).CredentialBlob, size).to_vec()
            };
            CredFree(credential.cast());
            Ok(Some(secret))
        }
    }

    fn save(target: &mut [u16], name: &str, secret: &[u8]) -> Result<()> {
        let (mut name, mut secret) = (wide(name), secret.to_vec());
        // SAFETY: zero is valid for every field.
        let mut credential: CREDENTIALW = unsafe { std::mem::zeroed() };
        credential.Type = CRED_TYPE_GENERIC;
        credential.TargetName = target.as_mut_ptr();
        credential.Comment = name.as_mut_ptr();
        credential.CredentialBlob = secret.as_mut_ptr();
        credential.CredentialBlobSize = secret.len() as u32;
        credential.Persist = CRED_PERSIST_LOCAL_MACHINE;
        // SAFETY: all pointers are valid during the call.
        if unsafe { CredWriteW(&credential, 0) } == 0 {
            return Err(io::Error::last_os_error().into());
        }
        Ok(())
    }

    /// Removes a piece and all after it.
    fn remove(site: u64, first: usize) -> Result<()> {
        for piece in first.. {
            // To be freed after the error is known, as freeing memory may forget it.
            let target = target(site, piece);
            // SAFETY: the name ends with a zero.
            if unsafe { CredDeleteW(target.as_ptr(), CRED_TYPE_GENERIC, 0) } == 0 {
                return last_error().map_or(Ok(()), |error| Err(error.into()));
            }
        }
        Ok(())
    }

    impl Secrets for Keyring {
        fn load(&self, site: u64) -> Result<Option<String>> {
            let mut secret = Vec::new();
            for index in 0.. {
                let Some(piece) = load(&target(site, index))? else {
                    if index == 0 {
                        return Ok(None);
                    }
                    break;
                };
                secret.extend_from_slice(&piece);
                if piece.len() < PIECE {
                    break;
                }
            }
            Ok(String::from_utf8(secret).ok())
        }

        fn save(&self, site: u64, name: &str, secret: &str) -> Result<()> {
            let secret = secret.as_bytes();
            let count = secret.len().div_ceil(PIECE).max(1);
            for index in 0..count {
                let end = secret.len().min((index + 1) * PIECE);
                let piece = &secret[index * PIECE..end];
                save(&mut target(site, index), name, piece)?;
            }
            // The one before may have been longer.
            remove(site, count)
        }

        fn remove(&self, site: u64) -> Result<()> {
            remove(site, 0)
        }
    }
}

#[cfg(not(any(windows, all(unix, not(target_os = "macos")))))]
mod system {
    use super::*;
    use ferro_vfs::ErrorKind;

    impl Secrets for Keyring {
        fn load(&self, _: u64) -> Result<Option<String>> {
            Ok(None)
        }
        fn save(&self, _: u64, _: &str, _: &str) -> Result<()> {
            Err(ErrorKind::Unsupported.into())
        }
        fn remove(&self, _: u64) -> Result<()> {
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Changes the keyring of whoever runs it, so `scripts/keyring-tests.sh`
    /// runs it with a temporary one.
    #[test]
    #[cfg_attr(not(windows), ignore = "needs a keyring")]
    fn passwords_are_kept() {
        // Nobody has a site with this number, which is a time in the past.
        const SITE: u64 = 1;
        let secret = "pässwörd 密碼 {\"\"}";
        Keyring.remove(SITE).unwrap();
        assert_eq!(Keyring.load(SITE).unwrap(), None);
        Keyring.save(SITE, "test", "old").unwrap();
        Keyring.save(SITE, "test", secret).unwrap();
        assert_eq!(Keyring.load(SITE).unwrap().as_deref(), Some(secret));
        // Those of some services are longer than Windows allows.
        for len in [6000, 2 * 2560, 2560, 0, 10] {
            let long = "x".repeat(len);
            Keyring.save(SITE, "test", &long).unwrap();
            assert_eq!(Keyring.load(SITE).unwrap(), Some(long), "{len}");
        }
        Keyring.save(SITE, "test", &"x".repeat(6000)).unwrap();
        Keyring.remove(SITE).unwrap();
        Keyring.remove(SITE).unwrap();
        assert_eq!(Keyring.load(SITE).unwrap(), None);
    }
}
