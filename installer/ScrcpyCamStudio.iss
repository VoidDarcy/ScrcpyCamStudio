#ifndef MyAppVersion
  #define MyAppVersion "1.1.1"
#endif

[Setup]
AppId={{D4B67B9C-7E8A-4D2C-9D39-8421B7C5E9F1}
AppName=Scrcpy Cam Studio
AppVersion={#MyAppVersion}
AppPublisher=Scrcpy Cam Studio
DefaultDirName={localappdata}\Programs\Scrcpy Cam Studio
DefaultGroupName=Scrcpy Cam Studio
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
SetupIconFile=..\assets\app.ico
UninstallDisplayIcon={app}\ScrcpyCamStudio.exe
Compression=lzma2/ultra64
SolidCompression=yes
WizardStyle=modern
OutputDir=..\release
OutputBaseFilename=ScrcpyCamStudio-Setup

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "Create a &Desktop icon"; GroupDescription: "Additional icons:"

[Files]
Source: "..\target\release\ScrcpyCamStudio.exe"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\Scrcpy Cam Studio"; Filename: "{app}\ScrcpyCamStudio.exe"; IconFilename: "{app}\ScrcpyCamStudio.exe"; Comment: "Phone Camera Studio for OBS & YouTube"
Name: "{autodesktop}\Scrcpy Cam Studio"; Filename: "{app}\ScrcpyCamStudio.exe"; IconFilename: "{app}\ScrcpyCamStudio.exe"; Tasks: desktopicon; Comment: "Phone Camera Studio for OBS & YouTube"

[Run]
Filename: "{app}\ScrcpyCamStudio.exe"; Description: "Launch Scrcpy Cam Studio"; Flags: nowait postinstall skipifsilent
