# RPM package for Soyuz, repackaging the prebuilt release tarball made by scripts/package.sh
# (soyuz-<version>-linux-<arch>.tar.gz, a PREFIX tree). Nothing is compiled here.
#
#   scripts/package.sh --rpm                       # builds the tarball, then this spec
#   rpmbuild -bb installer/linux/soyuz.spec \
#       --define "_sourcedir $PWD/dist" --define "soyuz_version 0.9.11"
#
# The org.freedesktop.FileManager1 D-Bus activation file is deliberately NOT installed:
# Soyuz writes it to the user's ~/.local/share/dbus-1/services/ only on opt-in
# (docs/RELEASING.md, "Linux").

%{!?soyuz_version: %global soyuz_version 0.9.11}
%{!?soyuz_arch: %global soyuz_arch %{_arch}}
# 1 when the tarball carries the FFmpeg runtime (scripts/package.sh --ffmpeg-dir sets it):
# lib/soyuz/lib*.so.* go to %{_libdir}/soyuz/ (private; the exe looks in
# <exe dir>/../lib/soyuz and ../lib64/soyuz), the licence texts next to LICENSE.
%{!?soyuz_ffmpeg: %global soyuz_ffmpeg 0}
%global appid io.github.ulaas.Soyuz
%{!?_metainfodir: %global _metainfodir %{_datadir}/metainfo}

# A prebuilt, already stripped Rust binary: no debuginfo package, no build-id links.
%global debug_package %{nil}
%global _build_id_links none
%global __strip /bin/true

# The bundled FFmpeg libraries are private: they must not satisfy any other package's
# dependency (they are not in the ld.so path), and this package must not depend on their
# sonames either (the user may replace the runtime, [media] ffmpeg_dir). libva / libdrm
# (VAAPI) stay ordinary automatic requires.
%global __provides_exclude_from ^%{_libdir}/soyuz/.*$
%global __requires_exclude ^lib(avcodec|avformat|avutil|swscale|swresample)\\.so

Name:           soyuz
Version:        %{soyuz_version}
Release:        1%{?dist}
Summary:        Keyboard-first file manager that never blocks
License:        MIT
URL:            https://github.com/ulaas/soyuz
Source0:        soyuz-%{soyuz_version}-linux-%{soyuz_arch}.tar.gz
ExclusiveArch:  x86_64 aarch64

# winit, wgpu and fontconfig are loaded with dlopen(), so the automatic ELF dependency
# scan does not see them.
Requires:       libxkbcommon
Requires:       fontconfig
Requires:       hicolor-icon-theme
Recommends:     libwayland-client
Recommends:     libxkbcommon-x11
Recommends:     libX11
Recommends:     libXcursor
Recommends:     libXi
Recommends:     libXrandr
Recommends:     vulkan-loader
Recommends:     mesa-vulkan-drivers
Recommends:     mesa-libEGL

%description
Soyuz is a file manager built around one promise: the window never stops
responding. Every copy, move, delete, extract or checksum runs as a background
job with progress, pause, resume, cancel, conflict handling, history and undo.
Tabs, dual panes, previews, search, archives, an embedded terminal and remote
locations, all keyboard-first.

%prep
%setup -q -n soyuz-%{soyuz_version}-linux-%{soyuz_arch}

%build
# Prebuilt by scripts/package.sh.

%install
install -Dm755 bin/soyuz %{buildroot}%{_bindir}/soyuz
# The terminal UI (`soyuz-tui [PATH]`).
install -Dm755 bin/soyuz-tui %{buildroot}%{_bindir}/soyuz-tui
install -Dm644 share/applications/soyuz.desktop %{buildroot}%{_datadir}/applications/soyuz.desktop
install -Dm644 share/metainfo/%{appid}.metainfo.xml %{buildroot}%{_metainfodir}/%{appid}.metainfo.xml
for icon in share/icons/hicolor/*/apps/soyuz.*; do
    install -Dm644 "$icon" "%{buildroot}%{_datadir}/${icon#share/}"
done
%if %{soyuz_ffmpeg}
install -d %{buildroot}%{_libdir}/soyuz
install -m644 lib/soyuz/lib*.so.* %{buildroot}%{_libdir}/soyuz/
install -d %{buildroot}%{_datadir}/licenses/soyuz/ffmpeg
install -m644 share/licenses/soyuz/ffmpeg/LICENSE.md share/licenses/soyuz/ffmpeg/BUILD.txt \
    share/licenses/soyuz/ffmpeg/SOURCES.txt %{buildroot}%{_datadir}/licenses/soyuz/ffmpeg/
%endif

%check
if command -v desktop-file-validate >/dev/null; then
    desktop-file-validate %{buildroot}%{_datadir}/applications/soyuz.desktop
fi
if command -v appstreamcli >/dev/null; then
    appstreamcli validate --no-net %{buildroot}%{_metainfodir}/%{appid}.metainfo.xml
fi
%{buildroot}%{_bindir}/soyuz --version
%{buildroot}%{_bindir}/soyuz-tui --version

%files
%license share/licenses/soyuz/LICENSE
%license share/licenses/soyuz/THIRD-PARTY-NOTICES.md
%doc share/doc/soyuz/README.md
%doc share/doc/soyuz/USER_GUIDE.md
%doc share/doc/soyuz/config.example.toml
%{_bindir}/soyuz
%{_bindir}/soyuz-tui
%{_datadir}/applications/soyuz.desktop
%{_datadir}/icons/hicolor/*/apps/soyuz.*
%{_metainfodir}/%{appid}.metainfo.xml
%if %{soyuz_ffmpeg}
%dir %{_libdir}/soyuz
%{_libdir}/soyuz/lib*.so.*
%license %{_datadir}/licenses/soyuz/ffmpeg/LICENSE.md
%{_datadir}/licenses/soyuz/ffmpeg/BUILD.txt
%{_datadir}/licenses/soyuz/ffmpeg/SOURCES.txt
%endif

%changelog
* Wed Dec 30 2026 The Soyuz contributors - 0.9.11-1
- Version 0.9.11: the system monitor's GPU page has load, engines, memory,
  clock and temperature for Apple GPUs and lists the programs that use each
  GPU; a GPU client shared by several processes counts once. The D-Bus
  libraries have their security fixes.

* Wed Dec 30 2026 The Soyuz contributors - 0.9.10-1
- Version 0.9.10: the system monitor's Sensors page sums up the hundreds of
  sensors of Apple laptops, with a switch to show all and a filter; a taskbar
  that starts does not freeze the windows.

* Wed Dec 23 2026 The Soyuz contributors - 0.9.9-1
- Version 0.9.9: Delete in the system monitor kills at once, Alt+Delete asks
  the program to close.

* Tue Dec 22 2026 The Soyuz contributors - 0.9.8-1
- Version 0.9.8: quick operations start at once, jobs run in parallel on one
  drive too, running jobs glow in the status bar instead of opening the
  activity panel.

* Mon Dec 21 2026 The Soyuz contributors - 0.9.7-1
- Version 0.9.7: update dependencies to their latest versions, TLS on aws-lc-rs.

* Sun Dec 20 2026 The Soyuz contributors - 0.9.6-1
- Version 0.9.6: Analyze disk usage skips system mounts, network shares and
  other drives (/mnt, /media, removable media) below the scanned folder.

* Sun Dec 20 2026 The Soyuz contributors - 0.9.5-1
- Version 0.9.5: the gallery's subfolder view shows media only and never
  hidden files or folders.

* Sun Dec 20 2026 The Soyuz contributors - 0.9.4-1
- Version 0.9.4: the gallery shows every subfolder's files; windows no longer
  change each other (sidebar, status bar, focus mode, closing a window); large
  3D models preview cleanly and Quick Look draws them on the GPU.

* Wed Dec 16 2026 The Soyuz contributors - 0.9.3-1
- Version 0.9.3: sidebar sections reorder from their headers (drag, or the
  header's menu), in the window and the terminal UI.

* Mon Dec 14 2026 The Soyuz contributors - 0.9.2-1
- Version 0.9.2: a setting changed right after another one is no longer briefly
  reverted; p521 0.14.1 (RUSTSEC-2026-0662).

* Mon Dec 14 2026 The Soyuz contributors - 0.9.1-1
- Version 0.9.1: disk, network, GPU and sensor cards in the system monitor collapse
  to one summary line; FBX models open in the 3D viewer; AppImage mounts are hidden
  from Devices by default.

* Sun Dec 13 2026 The Soyuz contributors - 0.9.0-1
- Redesign explorer navigation and file views, add folder actions and faster
  filtering, and separate Simple and Advanced settings.

* Sat Dec 12 2026 The Soyuz contributors - 0.8.16-1
- Version 0.8.16: window buttons and hover effects no longer leak between windows, and
  Snap Layouts works on every window on Windows 11.

* Fri Dec 11 2026 The Soyuz contributors - 0.8.15-1
- Version 0.8.15: pick the external terminal that "Open terminal here" starts, and a
  tidier Settings window with a Simple / Advanced switch.

* Fri Dec 11 2026 The Soyuz contributors - 0.8.14-1
- Version 0.8.14: a failing or hung drive no longer stalls This PC (drives are read
  in the background with a time limit and show as not responding).

* Mon Dec 07 2026 The Soyuz contributors - 0.8.13-1
- Version 0.8.13: the system's own tools on This PC's right-click menu (each also as
  administrator), a Run box, Shut down or sign out, and an inactive tab's close button
  closes it (0.8.12 was tagged but never released).

* Sun Dec 06 2026 The Soyuz contributors - 0.8.11-1
- Version 0.8.11: new viewers (DXF, 3D models, documents, spreadsheets, slides, EPUB,
  mail, notebooks, SQLite, GPS tracks, executables, MIDI, certificates and more), model and
  drawing thumbnails, a drive details panel with S.M.A.R.T. data and Eject on This PC, and
  Retry as administrator for jobs (Windows).

* Wed Dec 02 2026 The Soyuz contributors - 0.8.10-1
- Version 0.8.10: a finished search in the PDF viewer no longer stays at "searching"
  (its pages now report in order).

* Sat Nov 28 2026 The Soyuz contributors - 0.8.9-1
- Version 0.8.9: saved process filters in the system monitor (a funnel menu next to
  the filter box, Alt+F, and a manager to edit, reorder and delete them).

* Thu Nov 26 2026 The Soyuz contributors - 0.8.8-1
- Version 0.8.8: an item that cannot be moved, renamed or deleted on Windows because a
  program has it open names that program and offers to close or end it; a job waiting
  for an answer about an item that has disappeared cancels itself.

* Wed Nov 25 2026 The Soyuz contributors - 0.8.7-1
- Version 0.8.7: a built-in PDF viewer (sharp zoom, thumbnails and outline, find,
  selection and copy); PDF previews, thumbnails and search no longer need pdfium.

* Sat Nov 21 2026 The Soyuz contributors - 0.8.6-1
- Version 0.8.6: the system monitor shows every GPU, side by side on the GPU page, and
  one GPU and GPU memory column per adapter in the process table.

* Tue Nov 17 2026 The Soyuz contributors - 0.8.5-1
- Version 0.8.5: opening a new window while the main window is minimized no longer
  crashes (seen on Windows; the fix applies on every system).

* Mon Nov 16 2026 The Soyuz contributors - 0.8.4-1
- Version 0.8.4: Soyuz for the Mac (a signed and notarized disk image that updates itself
  in place); no change on Linux.

* Sun Nov 15 2026 The Soyuz contributors - 0.8.3-1
- Version 0.8.3: a Windows-only fix (the part of a window that a resize uncovers shows
  the app's background instead of white); no change on Linux.

* Thu Nov 12 2026 The Soyuz contributors - 0.8.2-1
- Version 0.8.2: releases are published by the release workflow as soon as they are
  built; no change in the app.

* Wed Nov 11 2026 The Soyuz contributors - 0.8.1-1
- Version 0.8.1: SQLite and rustix updated for security fixes (RUSTSEC-2026-0459,
  RUSTSEC-2026-0486).

* Wed Nov 11 2026 The Soyuz contributors - 0.8.0-1
- Version 0.8.0: a daily update check, on by default, and "Update and restart",
  which installs a release in one click.

* Sun Nov 08 2026 The Soyuz contributors - 0.7.5-1
- Version 0.7.5: the command palette starts installed applications, Store apps
  included, shown with their own icons.

* Sun Nov 08 2026 The Soyuz contributors - 0.7.4-1
- Version 0.7.4: the terminal system monitor draws like btop; live graphs draw at once
  after a restart; chart hover cards are no longer cut off; the smart folders section
  shows while the index is off.

* Sat Nov 07 2026 The Soyuz contributors - 0.7.3-1
- Version 0.7.3: the system monitor gets readings in every window, not only the main one.

* Sat Nov 07 2026 The Soyuz contributors - 0.7.2-1
- Version 0.7.2: operations of one kind share a notification that counts them and undoes
  them all; notifications behind the stack no longer queue up.

* Sat Nov 07 2026 The Soyuz contributors - 0.7.1-1
- Version 0.7.1: a drag to another window no longer trashes the original; a menu in one
  window no longer stops the shortcuts of newer windows; launched windows get the keyboard.

* Fri Nov 06 2026 The Soyuz contributors - 0.7.0-1
- Version 0.7.0: LCD subpixel text by default, normal hinting, softer text colour in
  the Orbit themes; Text smoothing setting.

* Fri Nov 06 2026 The Soyuz contributors - 0.6.0-1
- Version 0.6.0: system monitor in the window and the terminal UI (processes,
  resources, connections, services, optional recorded history, snapshots, compare).

* Thu Nov 05 2026 The Soyuz contributors - 0.5.12-1
- Version 0.5.12: security update (zip, russh, pageant); the cursor moves to a
  neighbour when the item under it is deleted.

* Thu Nov 05 2026 The Soyuz contributors - 0.5.11-1
- Version 0.5.11: the 0.5.10 changes, built. Undo of a move or rename no longer
  takes a new file that reused the old inode for the file it moved.

* Thu Nov 05 2026 The Soyuz contributors - 0.5.10-1
- Version 0.5.10: Open with program browser that remembers the choice; text
  size reaches every surface; tabular figures; natural sort about 16 times
  faster; data safety fixes (Enter on a focused Cancel, a config.toml that does
  not load, copying over a link, resumed remote transfers).

* Tue Nov 03 2026 The Soyuz contributors - 0.5.9-1
- Version 0.5.9: text and code previews use Hack at 13 pt (follows the code
  font size); clear the activity history; Delete moves to the trash without
  asking; no UI freeze when a job with thousands of items finishes.

* Sat Oct 31 2026 The Soyuz contributors - 0.5.8-1
- Version 0.5.8: the 0.5.7 changes, built (its release stopped on a Linux-only
  test failure); zstd updated for RUSTSEC-2026-0391 and RUSTSEC-2026-0395.

* Fri Oct 30 2026 The Soyuz contributors - 0.5.7-1
- Version 0.5.7: Run as root in the context menu; a shorter, configurable
  right-click menu (quick action buttons, submenus, entries for the file type
  first, tag dots, rarely used entries under More); Shift+F10 opens it from the
  keyboard.

* Wed Oct 28 2026 The Soyuz contributors - 0.5.6-1
- Version 0.5.6: build fix (a source comment tripped the no-shell-API check);
  no functional changes.

* Mon Oct 26 2026 The Soyuz contributors - 0.5.5-1
- Version 0.5.5: folders opened while Soyuz is minimized open at once,
  dragging files out of every Soyuz window into other apps works again, and
  a minimized main window no longer keeps redrawing.

* Mon Oct 26 2026 The Soyuz contributors - 0.5.4-1
- Version 0.5.4: programs show their own icons in every file view, read
  directly from the program file.

* Mon Oct 26 2026 The Soyuz contributors - 0.5.3-1
- Version 0.5.3: updated cryptography crates for the SMB and SSH clients
  close timing side channels (RUSTSEC-2026-0385, RUSTSEC-2026-0387).

* Sun Oct 25 2026 The Soyuz contributors - 0.5.2-1
- Version 0.5.2: all windows share one process and use much less memory,
  right-docked panels keep the file list readable, and HTML files and web
  links open correctly in Chrome and Edge.

* Fri Oct 23 2026 The Soyuz contributors - 0.5.1-1
- Version 0.5.1: files whose Windows default is a Store app open again,
  Store apps with a command alias are listed in Open with, and FFmpeg load
  errors keep the loader's reason.

* Thu Oct 22 2026 The Soyuz contributors - 0.5.0-1
- Version 0.5.0: tar and 7z archive editing, copying out of archives (also
  nested ones), Quick share over the local network, disk health on drive
  cards, Compare as treemap, duplicate-aware copies, PDF content search,
  server discovery, clipboard history, folder notes, focus mode and
  plain-language assistant requests with editable plans.

* Tue Oct 20 2026 The Soyuz contributors - 0.4.4-1
- Version 0.4.4: system folders (AppData, ProgramData, Temp; ~/.config,
  ~/.local/share, ~/.cache, /tmp) below the favorites, with a System divider
  to hide them.

* Mon Oct 19 2026 The Soyuz contributors - 0.4.3-1
- Version 0.4.3: copy and paste text with the system clipboard in every text
  field, paste pictures as files again, blank space below full folder listings
  for the folder menu, run programs on Enter (Linux).

* Fri Oct 16 2026 The Soyuz contributors - 0.4.2-1
- Version 0.4.2: egui 0.37 (colour emoji, kinetic scrolling, paste pictures as
  files), Open with… for unrecognized file types, dependency upgrades.

* Fri Oct 16 2026 The Soyuz contributors - 0.4.1-1
- Version 0.4.1: default apps per file type, a play / pause key for Quick Look,
  smaller debug builds.

* Thu Oct 15 2026 The Soyuz contributors - 0.4.0-1
- Version 0.4.0: media through the bundled FFmpeg libraries (playback, thumbnails,
  media tools, hardware decoding); the libraries are private under %{_libdir}/soyuz.

* Wed Oct 14 2026 The Soyuz contributors - 0.3.2-1
- Version 0.3.2.

* Wed Oct 14 2026 The Soyuz contributors - 0.3.1-1
- Version 0.3.1.

* Wed Oct 14 2026 The Soyuz contributors - 0.3.0-1
- Version 0.3.0.

* Sun Oct 11 2026 The Soyuz contributors - 0.2.0-1
- Version 0.2.0.

* Sun Oct 11 2026 The Soyuz contributors - 0.1.0-1
- First Linux package.
