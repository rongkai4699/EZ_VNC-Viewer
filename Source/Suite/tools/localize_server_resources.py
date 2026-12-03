"""Build input for the Server's Traditional Chinese resource-only language DLL."""
import json
import re
from localize_resources import SUITE, FORK, records, parameters

catalog_path = SUITE / 'NativeCore/zh-TW-server-resources.json'
catalog = json.loads(catalog_path.read_text(encoding='utf-8'))
overrides = json.loads((SUITE / 'NativeCore/zh-TW-overrides.json').read_text(encoding='utf-8'))
for key, item in catalog.items():
    if item['source'] in overrides:
        item['translation'] = overrides[item['source']]
text = (FORK / 'winvnc/winvnc/winvnc.rc').read_text(encoding='cp1252')
lines = text.splitlines(keepends=True)
for index, key, (start, end), source in records(text):
    item = catalog[key]
    if item['source'] != source or parameters(source) != parameters(item['translation']):
        raise ValueError('Server resource/format changed: ' + key)
    lines[index] = lines[index][:start] + item['translation'] + lines[index][end:]
text = ''.join(lines).replace('#include "afxres.h"', '#include <winres.h>')
text = text.replace('LANGUAGE LANG_ENGLISH, SUBLANG_NEUTRAL',
                    'LANGUAGE LANG_CHINESE, SUBLANG_CHINESE_TRADITIONAL')
text = text.replace('#pragma code_page(1252)', '#pragma code_page(65001)')
text = '#pragma code_page(65001)\n' + text
# Web assets are copied unchanged from the official binary after linking.
# They are not UI language resources and do not require the noVNC submodule.
text = re.sub(r'^\w+\s+(?:JS|HTML)\s+"[^"]+"\s*$', '', text, flags=re.MULTILINE)
(SUITE / 'NativeCore/ServerZhTW.rc').write_text(text, encoding='utf-8')
catalog_path.write_text(json.dumps(catalog,ensure_ascii=False,indent=2),encoding='utf-8')
print('Prepared',len(catalog),'Server resource strings with matching format arguments.')
