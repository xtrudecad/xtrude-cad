; SPDX-License-Identifier: GPL-3.0-or-later
; SPDX-FileCopyrightText: 2026 The Xtrude CAD Authors (see AUTHORS)
;
; Inno Setup 6 installer script for Xtrude CAD (64-bit Windows, per-user).
; Invoked by scripts/release/build_windows.sh, which passes:
;   /DAppVersion=<X.Y.Z[-rc.N]>
;   /DAppNumericVersion=<X.Y.Z.0>
;   /DStageDir=<path to staged files>
;   /DOutDir=<output folder>
;   /DOutputBase=<base filename without .exe>

#ifndef AppVersion
  #error AppVersion must be defined (run scripts/release/build_windows.sh)
#endif
#ifndef AppNumericVersion
  #error AppNumericVersion must be defined (run scripts/release/build_windows.sh)
#endif
#ifndef StageDir
  #error StageDir must be defined (run scripts/release/build_windows.sh)
#endif
#ifndef OutDir
  #error OutDir must be defined (run scripts/release/build_windows.sh)
#endif
#ifndef OutputBase
  #error OutputBase must be defined (run scripts/release/build_windows.sh)
#endif

[Setup]
; Fixed GUID so installing a newer version upgrades in place.
AppId={{8E3C6F2A-4D71-4B9E-9A52-1C8F3E6B0D47}
AppName=Xtrude CAD
AppVersion={#AppVersion}
AppVerName=Xtrude CAD {#AppVersion}
AppPublisher=The Xtrude CAD Authors
AppPublisherURL=https://xtrudecad.org
AppSupportURL=https://xtrudecad.org/#contact
AppUpdatesURL=https://github.com/xtrudecad/xtrude-cad/releases
VersionInfoVersion={#AppNumericVersion}
VersionInfoProductName=Xtrude CAD
VersionInfoProductTextVersion={#AppVersion}
DefaultDirName={autopf}\Xtrude CAD
DefaultGroupName=Xtrude CAD
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
ChangesAssociations=yes
LicenseFile={#StageDir}\LICENSE
SetupIconFile=..\..\resources\icons\xtrude.ico
UninstallDisplayIcon={app}\xtrude.exe
UninstallDisplayName=Xtrude CAD
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
OutputDir={#OutDir}
OutputBaseFilename={#OutputBase}

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
Source: "{#StageDir}\xtrude.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#StageDir}\xtrude-step.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#StageDir}\*.dll"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#StageDir}\LICENSE"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#StageDir}\README.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#StageDir}\AUTHORS"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\Xtrude CAD"; Filename: "{app}\xtrude.exe"
Name: "{autodesktop}\Xtrude CAD"; Filename: "{app}\xtrude.exe"; Tasks: desktopicon

[Registry]
; Associate .xtrude documents only (per-user under HKCU); removed on uninstall.
; User settings in %APPDATA%\xtrude are left untouched on uninstall.
Root: HKCU; Subkey: "Software\Classes\.xtrude"; ValueType: string; ValueName: ""; ValueData: "XtrudeCAD.Document"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\Classes\XtrudeCAD.Document"; ValueType: string; ValueName: ""; ValueData: "Xtrude CAD Document"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\Classes\XtrudeCAD.Document\DefaultIcon"; ValueType: string; ValueName: ""; ValueData: "{app}\xtrude.exe,0"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\Classes\XtrudeCAD.Document\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\xtrude.exe"" ""%1"""; Flags: uninsdeletekey

[Run]
Filename: "{app}\xtrude.exe"; Description: "{cm:LaunchProgram,Xtrude CAD}"; Flags: nowait postinstall skipifsilent
