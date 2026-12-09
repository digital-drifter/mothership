mod common;

use common::TestDaemon;
use msd_protocol::Endpoint;

#[cfg(unix)]
mod unix {
    use super::*;
    use msctl::client::{Client, ClientError, ConnectOptions};
    use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
    use std::path::{Path, PathBuf};
    use std::process::{Command, Stdio};

    /// A short private root (socket paths must stay under the `sun_path` limit).
    fn root() -> tempfile::TempDir {
        tempfile::Builder::new()
            .prefix("m")
            .tempdir_in("/tmp")
            .unwrap()
    }

    fn folder_under(root: &Path) -> PathBuf {
        let uid = unsafe { libc::getuid() };
        if cfg!(target_os = "macos") {
            root.join(format!("msd-{uid}"))
        } else {
            root.join("msd")
        }
    }

    #[test]
    fn socket_dir_is_private() {
        let daemon = TestDaemon::start();
        let Endpoint::Unix(path) = msd_protocol::endpoint(&daemon.instance).unwrap() else {
            panic!("unix endpoint expected");
        };
        let dir = std::fs::metadata(path.parent().unwrap()).unwrap();
        assert_eq!(dir.mode() & 0o777, 0o700);
        let sock = std::fs::metadata(&path).unwrap();
        assert_eq!(sock.mode() & 0o777, 0o600);
    }

    #[test]
    fn refuses_world_readable_socket_dir() {
        let root = root();
        let dir = folder_under(root.path());
        std::fs::create_dir(&dir).unwrap();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_msd"))
            .args(["--instance", "x", "--log-stderr"])
            .env("TMPDIR", root.path())
            .env("XDG_RUNTIME_DIR", root.path())
            .stdin(Stdio::null())
            .output()
            .unwrap();
        assert!(!out.status.success());
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(stderr.contains(&dir.display().to_string()), "{stderr}");
    }

    #[test]
    fn refusal_is_written_to_the_log_file() {
        let root = root();
        let dir = folder_under(root.path());
        std::fs::create_dir(&dir).unwrap();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
        let home = root.path().join("home");
        let state = root.path().join("state");
        std::fs::create_dir(&home).unwrap();
        std::fs::create_dir(&state).unwrap();
        let status = Command::new(env!("CARGO_BIN_EXE_msd"))
            .args(["--instance", "x"])
            .env("TMPDIR", root.path())
            .env("XDG_RUNTIME_DIR", root.path())
            .env("HOME", &home)
            .env("XDG_STATE_HOME", &state)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .unwrap();
        assert!(!status.success());
        let log_dir = if cfg!(target_os = "macos") {
            home.join("Library/Application Support/Mothership/msd/x")
        } else {
            state.join("mothership/msd/x")
        };
        let mut logged = String::new();
        for entry in std::fs::read_dir(&log_dir).unwrap() {
            logged.push_str(&std::fs::read_to_string(entry.unwrap().path()).unwrap());
        }
        assert!(logged.contains(&dir.display().to_string()), "{logged}");
    }

    fn missing_msd() -> ConnectOptions {
        // A daemon that was (wrongly) started would need this path; it can't be.
        ConnectOptions {
            spawn_if_missing: true,
            msd_path: Some("/nonexistent/msd".into()),
            idle_exit_secs: Some(2),
            ..Default::default()
        }
    }

    #[tokio::test]
    async fn client_refuses_foreign_socket_dir() {
        let root = root();
        let dir = folder_under(root.path());
        std::fs::create_dir(&dir).unwrap();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
        let endpoint = Endpoint::Unix(dir.join("x.sock"));

        let err = Client::connect_to("x", &endpoint, ConnectOptions::default())
            .await
            .err()
            .unwrap();
        let ClientError::Io(e) = err else {
            panic!("expected Io, got {err:?}")
        };
        assert_eq!(e.kind(), std::io::ErrorKind::PermissionDenied);
        assert!(e.to_string().contains(&dir.display().to_string()), "{e}");

        // With spawning allowed it still refuses, and never reaches the missing binary.
        let err = Client::connect_to("x", &endpoint, missing_msd())
            .await
            .err()
            .unwrap();
        let ClientError::Io(e) = err else {
            panic!("expected Io, got {err:?}")
        };
        assert_eq!(e.kind(), std::io::ErrorKind::PermissionDenied);
        assert!(!dir.join("x.sock").exists());
    }

    #[tokio::test]
    async fn client_refuses_symlinked_socket_dir() {
        let root = root();
        let real = root.path().join("real");
        std::fs::create_dir(&real).unwrap();
        std::fs::set_permissions(&real, std::fs::Permissions::from_mode(0o700)).unwrap();
        let link = root.path().join("link");
        symlink(&real, &link).unwrap();
        let endpoint = Endpoint::Unix(link.join("x.sock"));
        let err = Client::connect_to("x", &endpoint, missing_msd())
            .await
            .err()
            .unwrap();
        let ClientError::Io(e) = err else {
            panic!("expected Io, got {err:?}")
        };
        assert_eq!(e.kind(), std::io::ErrorKind::PermissionDenied);
    }
}

#[test]
fn verify_peer_accepts_own_daemon() {
    let daemon = TestDaemon::start();
    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(async {
        // `connect` runs the peer check on every connection.
        daemon.client().await;
    });
    #[cfg(unix)]
    {
        use std::os::fd::AsFd;
        let Endpoint::Unix(path) = msd_protocol::endpoint(&daemon.instance).unwrap() else {
            panic!("unix endpoint expected");
        };
        let stream = std::os::unix::net::UnixStream::connect(path).unwrap();
        msd_protocol::verify_peer(stream.as_fd()).unwrap();
    }
    #[cfg(windows)]
    {
        use std::os::windows::io::AsHandle;
        let Endpoint::Pipe(name) = msd_protocol::endpoint(&daemon.instance).unwrap() else {
            panic!("pipe endpoint expected");
        };
        let file = common::open_pipe(&name);
        msd_protocol::verify_peer(file.as_handle()).unwrap();
    }
}

#[cfg(windows)]
#[test]
fn pipe_dacl_is_owner_only() {
    use std::os::windows::io::AsRawHandle;
    use std::ptr::null_mut;
    use windows_sys::Win32::Foundation::{HANDLE, LocalFree};
    use windows_sys::Win32::Security::Authorization::{
        ConvertSecurityDescriptorToStringSecurityDescriptorW, ConvertSidToStringSidW,
        GetSecurityInfo, SE_KERNEL_OBJECT,
    };
    use windows_sys::Win32::Security::{
        ACCESS_ALLOWED_ACE, ACE_HEADER, ACL, ACL_SIZE_INFORMATION, AclSizeInformation,
        DACL_SECURITY_INFORMATION, GetAce, GetAclInformation,
    };

    fn wide_to_string(p: *const u16) -> String {
        unsafe {
            let mut n = 0;
            while *p.add(n) != 0 {
                n += 1;
            }
            String::from_utf16_lossy(std::slice::from_raw_parts(p, n))
        }
    }

    let daemon = TestDaemon::start();
    let Endpoint::Pipe(name) = msd_protocol::endpoint(&daemon.instance).unwrap() else {
        panic!("pipe endpoint expected");
    };
    let file = common::open_pipe(&name);
    let me = msd_protocol::current_user_sid().unwrap();
    unsafe {
        let mut dacl: *mut ACL = null_mut();
        let mut sd = null_mut();
        let rc = GetSecurityInfo(
            file.as_raw_handle() as HANDLE,
            SE_KERNEL_OBJECT,
            DACL_SECURITY_INFORMATION,
            null_mut(),
            null_mut(),
            &mut dacl,
            null_mut(),
            &mut sd,
        );
        assert_eq!(rc, 0, "GetSecurityInfo failed");

        let mut sddl: *mut u16 = null_mut();
        assert_ne!(
            ConvertSecurityDescriptorToStringSecurityDescriptorW(
                sd,
                1,
                DACL_SECURITY_INFORMATION,
                &mut sddl,
                null_mut()
            ),
            0
        );
        let sddl_text = wide_to_string(sddl);
        LocalFree(sddl.cast());
        assert!(
            !sddl_text.contains(";WD)") && !sddl_text.contains(";AN)"),
            "{sddl_text}"
        );

        let mut info: ACL_SIZE_INFORMATION = std::mem::zeroed();
        assert_ne!(
            GetAclInformation(
                dacl,
                (&mut info as *mut ACL_SIZE_INFORMATION).cast(),
                std::mem::size_of::<ACL_SIZE_INFORMATION>() as u32,
                AclSizeInformation,
            ),
            0
        );
        assert_eq!(info.AceCount, 1, "{sddl_text}");
        let mut ace = null_mut();
        assert_ne!(GetAce(dacl, 0, &mut ace), 0);
        let header = &*(ace as *const ACE_HEADER);
        assert_eq!(header.AceType, 0, "expected an allow ACE: {sddl_text}");
        let allowed = &*(ace as *const ACCESS_ALLOWED_ACE);
        let mut wide: *mut u16 = null_mut();
        assert_ne!(
            ConvertSidToStringSidW(
                (&allowed.SidStart as *const u32).cast_mut().cast(),
                &mut wide
            ),
            0
        );
        let ace_sid = wide_to_string(wide);
        LocalFree(wide.cast());
        LocalFree(sd);
        assert_eq!(ace_sid, me, "{sddl_text}");
    }
}
