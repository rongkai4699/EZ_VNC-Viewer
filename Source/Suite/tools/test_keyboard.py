"""Build/test keyboard dispatch with synthetic events and owned hidden windows."""
from pathlib import Path
import os,subprocess
SUITE=Path(__file__).resolve().parents[1]
BUILD=SUITE.parent/'NativeBuild/KeyboardTests'
BUILD.mkdir(parents=True,exist_ok=True)
where=Path(os.environ['ProgramFiles(x86)'])/'Microsoft Visual Studio/Installer/vswhere.exe'
vs=Path(subprocess.check_output([str(where),'-latest','-products','*','-requires','Microsoft.VisualStudio.Component.VC.Tools.x86.x64','-property','installationPath'],encoding='utf-8').strip())
subprocess.run([str(vs/'MSBuild/Current/Bin/MSBuild.exe'),str(SUITE/'NativeCore/KeyboardTests.vcxproj'),'/t:Build','/p:Configuration=Release','/p:Platform=x64','/v:minimal','/nologo'],check=True)
subprocess.run([str(BUILD/'KeyboardTests.exe'),str(BUILD)],check=True)
