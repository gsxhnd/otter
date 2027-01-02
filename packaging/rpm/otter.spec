%global debug_package %{nil}

Name:           otter
Version:        %{otter_version}
Release:        1
Summary:        基于 FFmpeg 的视频批处理工具
License:        MIT
URL:            https://github.com/gsxhnd/otter

Source0:        otter
Source1:        LICENSE
Source2:        otter.desktop

Requires:       ffmpeg
Requires:       fontconfig
Requires:       xdg-utils
Requires:       (zenity or kdialog or xdg-desktop-portal-gtk or xdg-desktop-portal-kde or xdg-desktop-portal-gnome)

%description
基于 FFmpeg 的视频批处理工具，提供 Rust 桌面界面（GUI）。
支持视频转码、添加字幕、添加字体、提取音频 / 字幕的任意组合。

%prep

%build

%install
install -Dpm 0755 %{SOURCE0} %{buildroot}%{_bindir}/otter
install -Dpm 0644 %{SOURCE1} %{buildroot}%{_datadir}/licenses/%{name}/LICENSE
install -Dpm 0644 %{SOURCE2} %{buildroot}%{_datadir}/applications/%{name}.desktop

%files
%{_bindir}/otter
%{_datadir}/applications/%{name}.desktop
%license %{_datadir}/licenses/%{name}/LICENSE

%changelog
