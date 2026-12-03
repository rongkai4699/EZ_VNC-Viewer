"""Read compiled resources without running apps or interacting with user windows."""
from pathlib import Path
import ctypes as c
from ctypes import wintypes as w
import hashlib
import json
import re
import zipfile
from localize_resources import SUITE,FORK,parameters
from server_web_resources import k,pointer

u = c.WinDLL('user32',use_last_error=True)
u.LoadStringW.argtypes=[w.HINSTANCE,w.UINT,w.LPWSTR,c.c_int]
u.LoadStringW.restype=c.c_int


def decoded(text):
    escapes={'n':'\n','r':'\r','t':'\t','0':'\0','"':'"','\\':'\\'}
    return re.sub(r'\\([nrt0"\\])',lambda m:escapes[m[1]],text.replace('""','"'))


def data(module,kind,identity,language=0x404):
    resource=k.FindResourceExW(module,pointer(kind),pointer(identity),language)
    assert resource,(kind,identity,language)
    return c.string_at(k.LockResource(k.LoadResource(module,resource)),k.SizeofResource(module,resource))


allowed={'ALT GR','CTRL','ALT','kbit/s','UltraVNC SC','MS-Logon','TLS','GitHub',
         'Mastodon','Bluesky','Facebook','X/Twitter','Reddit','OpenHub','WVNC'}
totals={}
for product,binary,header,catalog in [
    ('Viewer',FORK/'vncviewer/x64/Release/vncviewer.exe',FORK/'vncviewer/res/resource.h','zh-TW-resources.json'),
    ('Server',SUITE.parent/'NativeBuild/winvnclang_zhtw.dll',FORK/'winvnc/winvnc/resource.h','zh-TW-server-resources.json')]:
    translations=json.loads((SUITE/'NativeCore'/catalog).read_text(encoding='utf-8'))
    identifiers={key:int(value)for key,value in re.findall(r'^#define\s+(\w+)\s+(\d+)\b',header.read_text(encoding='utf-8',errors='replace'),re.M)}
    module=k.LoadLibraryExW(str(binary),None,0x22)
    assert module
    checked=0
    try:
        for key,item in translations.items():
            source,text=item['source'],item['translation']
            assert parameters(source)==parameters(text),key
            assert not re.search('[连电脑关设传输图声网标显选删启认储夹监远复码库览账页键盘贴户务]',text),('Simplified glyph',key)
            if re.search('[A-Za-z]{3}',text) and not re.search('[\u3400-\u9fff]',text):
                assert text in allowed or text.startswith(('https://','http://')),('Untranslated UI resource',key,text)
            expected=decoded(text).split('\0')[0]
            if key.startswith('string:'):
                identity=identifiers[key.split(':')[1]]
                data(module,6,(identity>>4)+1)  # ensure zh-TW, not an English fallback
                buffer=c.create_unicode_buffer(8192)
                u.LoadStringW(module,identity,buffer,len(buffer))
                assert buffer.value==expected,('Compiled string mismatch',key)
                checked+=1
            elif key.startswith('caption:'):
                identity=identifiers[key.split(':')[1]]
                assert expected.encode('utf-16le') in data(module,5,identity),key
                checked+=1
        if product=='Server':
            with zipfile.ZipFile(SUITE/'NativeCore/ServerWebResources.zip')as archive:
                assets=json.loads(archive.read('manifest.json'))['resources']
                for item in assets:
                    payload=data(module,item['type'],item['name'],item['language'])
                    assert hashlib.sha256(payload).hexdigest()==item['sha256']
        totals[product]={'catalog_entries':len(translations),'compiled_strings_and_captions':checked}
    finally:k.FreeLibrary(module)
(SUITE/'localization-results.json').write_text(json.dumps(totals,indent=2),encoding='utf-8')
print('PASS: Traditional Chinese catalogs, format arguments, compiled resources and unchanged Server web assets:',totals)
