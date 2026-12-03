"""One-time catalog seed; requires OpenCC in ../NativeBuild/python-l10n."""
from pathlib import Path
import json
import re
import sys
from localize_resources import records, parameters, SUITE, FORK, CATALOG

sys.path.insert(0, str(SUITE.parent / 'NativeBuild/python-l10n'))
from opencc import OpenCC

converter = OpenCC('s2twp')
server = '--server' in sys.argv
if server:
    current = list(records((FORK / 'winvnc/winvnc/winvnc.rc').read_text(encoding='cp1252')))
    legacy_path = FORK / 'translations/winvnc/ChineseTW/winvnc.rc'
    CATALOG = SUITE / 'NativeCore/zh-TW-server-resources.json'
else:
    import zipfile
    with zipfile.ZipFile(SUITE.parent / 'ThirdParty/UltraVNC-1.8.3.1-source.zip') as archive:
        name = next(name for name in archive.namelist() if name.endswith('/vncviewer/res/vncviewer.rc'))
        current = list(records(archive.read(name).decode('utf-8-sig')))
    legacy_path = FORK / 'translations/vncviewer/ChineseTW/vncviewer.rc'
legacy = {key: text for _, key, _, text in records(
    legacy_path.read_text(encoding='utf-8-sig'))}
terms = {'查看器':'檢視器','文件夾':'資料夾','文件傳輸':'檔案傳輸','文件':'檔案',
         '端口':'連接埠','鼠標':'滑鼠','剪貼板':'剪貼簿','窗口':'視窗','默認':'預設',
         '設置':'設定','遠程':'遠端','本地':'本機','重連':'重新連線','字節':'位元組',
         '緩存':'快取','用戶名':'使用者名稱','屏幕':'螢幕'}
result = {}
missing = []
for _, key, _, source in current:
    translated = legacy.get(key, '')
    if not re.search('[\u3400-\u9fff]', translated) or parameters(source) != parameters(translated):
        translated = source
    else:
        translated = converter.convert(translated)
        for old, new in terms.items():
            translated = translated.replace(old, new)
        translated = re.sub('連接(?!埠)', '連線', translated)
    result[key] = {'source': source, 'translation': translated}
    if translated == source and re.search('[A-Za-z]{3}', source):
        missing.append((key, source))
CATALOG.write_text(json.dumps(result, ensure_ascii=False, indent=2), encoding='utf-8')
print('Resource records:', len(result), 'untranslated/proper names:', len(missing))
for key, source in missing:
    print(key, '=', source)
