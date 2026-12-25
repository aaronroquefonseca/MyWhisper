# build.sh sets the version from Cargo.toml and makes the source archive.
%global debug_package %{nil}
%global _lto_cflags %{nil}

Name:           mywhisper
Version:        0
Release:        1%{?dist}
Summary:        Voice dictation with on-device transcription
License:        MIT
URL:            https://github.com/aaronroquefonseca/MyWhisper
Source0:        %{name}-%{version}.tar.gz
ExclusiveArch:  x86_64

BuildRequires:  cargo
BuildRequires:  desktop-file-utils
BuildRequires:  gcc
BuildRequires:  perl-interpreter
BuildRequires:  python3
BuildRequires:  systemd-rpm-macros
BuildRequires:  pkgconfig(alsa)
BuildRequires:  pkgconfig(gtk4) >= 4.22
BuildRequires:  pkgconfig(gtk4-layer-shell-0)
BuildRequires:  pkgconfig(libadwaita-1) >= 1.5
BuildRequires:  pkgconfig(openssl)
Requires:       ca-certificates
Requires:       hicolor-icon-theme
# parec records the microphone.
Requires:       pulseaudio-utils
# The text cleanup engine, which the app downloads, links these.
Requires:       libssl.so.3()(64bit)
Requires:       libcrypto.so.3()(64bit)
Requires:       libgomp.so.1()(64bit)
Requires:       wl-clipboard
Requires:       wtype
Recommends:     xclip
Recommends:     xdotool
Suggests:       ydotool

%description
Hold a shortcut, speak, and the text appears in the app you are using.
Transcribe on this computer, on your own server or with a cloud provider.

%prep
%autosetup

%build
cd apps/linux
# aws-lc refuses optimisation flags from outside for one file. Cargo sets its
# own; Fedora's hardening flags stay.
export CFLAGS="${CFLAGS//-O2/}"
cargo build --release --locked --bin mywhisper
python3 packaging/release.py --notices-output notices

%install
install -Dm755 apps/linux/target/release/mywhisper %{buildroot}%{_bindir}/mywhisper
install -Dm644 apps/linux/packaging/systemd/mywhisper.service %{buildroot}%{_userunitdir}/mywhisper.service
install -Dm644 assets/applications/com.mywhisper.App.desktop %{buildroot}%{_datadir}/applications/com.mywhisper.App.desktop
install -Dm644 assets/icons/app-icon.svg %{buildroot}%{_datadir}/icons/hicolor/scalable/apps/com.mywhisper.App.svg
install -Dm644 assets/icons/symbolic.svg %{buildroot}%{_datadir}/icons/hicolor/symbolic/apps/com.mywhisper.App-symbolic.svg

%check
desktop-file-validate %{buildroot}%{_datadir}/applications/com.mywhisper.App.desktop

%post
%systemd_user_post mywhisper.service

%preun
%systemd_user_preun mywhisper.service

%postun
%systemd_user_postun_with_restart mywhisper.service

%files
%license LICENSE apps/linux/notices/*
%{_bindir}/mywhisper
%{_userunitdir}/mywhisper.service
%{_datadir}/applications/com.mywhisper.App.desktop
%{_datadir}/icons/hicolor/*/apps/com.mywhisper.App*.svg
