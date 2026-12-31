#[cfg(target_os = "linux")]
fn detect_linux_package_format(
    is_appimage: bool,
    has_debian_version: bool,
    has_redhat_or_fedora_release: bool,
    os_release: Option<&str>,
) -> Option<&'static str> {
    if is_appimage {
        return Some("appimage");
    }
    if has_debian_version {
        return Some("deb");
    }
    if has_redhat_or_fedora_release {
        return Some("rpm");
    }
    if let Some(content) = os_release {
        let lower = content.to_ascii_lowercase();
        if lower.contains("debian") || lower.contains("ubuntu") {
            return Some("deb");
        }
        if lower.contains("fedora")
            || lower.contains("rhel")
            || lower.contains("centos")
            || lower.contains("suse")
        {
            return Some("rpm");
        }
    }
    None
}

/// Returns a custom updater target string on Linux (`linux-<arch>-appimage`, `linux-<arch>-deb`,
/// or `linux-<arch>-rpm`) so AppImage, `.deb`, and `.rpm` installations resolve to their
/// respective packages in `latest.json`. Returns `None` on other platforms so Tauri uses its
/// default target.
#[tauri::command]
pub async fn get_updater_target() -> Option<String> {
    #[cfg(target_os = "linux")]
    {
        match tauri::async_runtime::spawn_blocking(|| {
            use std::path::Path;

            let is_appimage = std::env::var_os("APPIMAGE").is_some();
            let has_debian = Path::new("/etc/debian_version").exists();
            let has_rpm_release = Path::new("/etc/redhat-release").exists()
                || Path::new("/etc/fedora-release").exists();
            let os_release = std::fs::read_to_string("/etc/os-release").ok();

            let pkg = detect_linux_package_format(
                is_appimage,
                has_debian,
                has_rpm_release,
                os_release.as_deref(),
            )?;

            Some(format!("linux-{}-{pkg}", std::env::consts::ARCH))
        })
        .await
        {
            Ok(target) => target,
            Err(err) => {
                tracing::warn!(error = %err, "Failed to detect Linux updater package target");
                None
            }
        }
    }

    #[cfg(not(target_os = "linux"))]
    {
        None
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::detect_linux_package_format;

    #[test]
    fn detects_appimage_before_distro_packages() {
        assert_eq!(
            detect_linux_package_format(true, true, true, Some("ID=ubuntu\n")),
            Some("appimage")
        );
        assert_eq!(
            detect_linux_package_format(true, false, false, Some("ID=arch\n")),
            Some("appimage")
        );
    }

    #[test]
    fn detects_debian_and_ubuntu_as_deb() {
        assert_eq!(
            detect_linux_package_format(false, true, false, None),
            Some("deb")
        );
        assert_eq!(
            detect_linux_package_format(false, false, false, Some("ID=ubuntu\nID_LIKE=debian\n")),
            Some("deb")
        );
    }

    #[test]
    fn detects_fedora_and_rhel_as_rpm() {
        assert_eq!(
            detect_linux_package_format(false, false, true, None),
            Some("rpm")
        );
        assert_eq!(
            detect_linux_package_format(false, false, false, Some("ID=fedora\n")),
            Some("rpm")
        );
    }

    #[test]
    fn returns_none_for_unknown_linux_distro() {
        assert_eq!(
            detect_linux_package_format(false, false, false, Some("ID=arch\n")),
            None
        );
    }
}
