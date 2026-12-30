# Updates and releases

The [release workflow](../../../.github/workflows/release.yml) assembles 18 downloads, `latest.json` and `velt_<version>_checksums.txt`. Run **release → Run workflow → dry_run** against a proposed revision to exercise all four hosted runners without creating a tag or publishing.

## Release contract

The prefix is `velt_<version>_<platform>`. The compatibility suffix selects the independent `io.velt.gpui` profile. Both sets of files contain the same GPUI program. Windows also builds the `portable` feature for the standalone executable.

| Platform | Rust target | Standard suffixes | Compatibility suffixes |
| --- | --- | --- | --- |
| `linux_amd64` | `x86_64-unknown-linux-gnu` | `.deb`, `.AppImage`, `.tar.gz` | `_gpui`, `_gpui.tar.gz` |
| `windows_amd64` | `x86_64-pc-windows-msvc` | `_setup.exe`, `_portable.exe`, `.zip` | `_gpui.zip`, `_gpui.exe` |
| `darwin_arm64` | `aarch64-apple-darwin` | `.dmg`, `.tar.gz` | `_gpui.dmg`, `_gpui.tar.gz` |
| `darwin_amd64` | `x86_64-apple-darwin` | `.dmg`, `.tar.gz` | `_gpui.dmg`, `_gpui.tar.gz` |

1. **Prepare** reads tags at the checked-out revision and determines the next version. A manual `release_as` must be greater than the latest tag for a new release. With no tags the fallback is the workspace version in [Cargo.toml](../../../Cargo.toml). `VELT_VERSION` feeds the Rust binary, PE version resource, app bundles and package names.
2. **Build** uses native Linux, Windows and macOS hosts with the pinned Rust toolchain. The [dependency check](../../../scripts/verify-native.py) inspects the effective target graph with build dependencies and all features. Linux also checks formatting and runs Clippy with all features. Each job runs workspace tests, produces its own `release-<platform>` artifact and validates the installed layout.
3. **Verify** runs [release-assets.py](../../../scripts/release-assets.py) against the four downloaded directories. It rejects missing, empty, extra or duplicated files, validates ZIP and tar contents and checks macOS identity and microphone metadata. It generates checksums from the actual bytes and verifies them before uploading the combined artifact.
4. **Publish** is the only job with write access. For a publishing run on `master`, it rechecks checksums and confirms that the tag points to the verified revision or creates it. It uses a draft for a new release, copies the release notes into the manifest, uploads packages and checksums before the manifest, then promotes the release. PRs and dry runs end after verification.

The Linux and Windows jobs compare the compatibility executables with the standard package byte for byte. On Windows, the ZIP continues to receive ZIP updates so it uses the normal Windows profile by default. Only explicit portable mode chooses the dedicated portable EXE.

The [Linux packager](../../../scripts/package_linux.py) builds a Debian tree and an AppDir. The optional local RPM uses the same tree. AppImage tooling and its runtime are checked against pinned SHA-256 values. If a continuous upstream release changes, review the official [appimagetool](https://github.com/AppImage/appimagetool/releases) and [runtime](https://github.com/AppImage/type2-runtime/releases) assets before replacing the two pins. To use an existing verified cache set `VELT_APPIMAGE_TOOLS` to a directory containing `appimagetool` and `runtime-x86_64`.

Windows packages use the [bilingual NSIS installer](../../../assets/windows/installer.nsi). The [Windows check](../../../scripts/verify-windows.ps1) requires a disposable hosted runner. It exercises silent install, the Start Menu shortcut, standard ZIP, opt-in portable storage, renamed portable EXE and uninstall. The macOS job checks the architecture, ad hoc signature, microphone metadata and DMG, mounts both disk images read-only and checks the bundled CLI. The release does not include Apple notarization or Windows Authenticode signing.

## Client behavior

[Installation detection](../../../native/src/installation.rs) resolves the package before [the updater](../../../crates/velt-desktop/src/updater.rs) starts. Preferences include automatic checks, the last check timestamp and the skipped version. An automatic check is due every 24 hours. Settings can request a manual check.

| Installation | Update behavior |
| --- | --- |
| Writable Linux x64 AppImage | Verify the running AppDir and image header. Verify the download and atomically replace the image. Restart the original image path. |
| Writable Linux x64 quick install | Verify the archive and replace `~/.local/bin/velt`. Refresh desktop assets and the version stamp. |
| Writable Linux x64 compatibility install | Verify the standalone ELF for `~/.local/bin/velt-gpui` and replace only that file. |
| System-managed or read-only Linux install | Offer a manual download. The DEB installation also displays the local package command. |
| macOS | Offer the correct DMG. Standard installs also offer the Terminal command and guidance for disk image or translocated launches. |
| Windows | Classify explicit portable mode, NSIS, quick install or standalone executable. Offer the matching package and the PowerShell command where applicable. |
| Development | Checks are normally disabled. The standard debug app accepts `VELT_UPDATE_ENDPOINT` for manual testing. |

Each entry in `assets.velt` or `assets.gpui` must advertise the expected filename for the active target. The updater constructs its own download URL. The Linux compatibility field `gpui_linux_amd64` remains available. A legacy release with only the old standard channel cannot replace a native standard installation.

The [update client](../../../crates/velt-core/src/update/) uses a separate HTTP client. It bounds the manifest to 256 KiB, checksums to 64 KiB and downloads to 256 MiB. Downloading can be canceled. The application defers quit during installation. Restart clears the in-memory conversation and temporary keys.

## Rollback

Pause publication if a package cannot start, a checksum differs, a release contains the wrong architecture or a profile cannot be reopened. Keep the last verified release available. If a broken release was made latest, the maintainer can restore the previous verified release as latest in GitHub and issue a higher patch from a corrected revision. Existing clients do not automatically downgrade.

For a manual rollback quit Velt, back up the profile and replace the app with the matching verified package. Keep `velt-data` in place for portable installations. Check the version, shortcut, connection, stored preferences and voice settings before resuming publication. Record the revision, affected target, logs and redacted evidence on the release issue.
