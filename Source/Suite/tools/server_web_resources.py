"""Preserve the official Server's embedded web payload byte-for-byte in its language DLL."""
from pathlib import Path
import ctypes as c
from ctypes import wintypes as w
import hashlib
import json
import zipfile

SUITE = Path(__file__).resolve().parents[1]
ARCHIVE = SUITE / 'NativeCore/ServerWebResources.zip'
k = c.WinDLL('kernel32', use_last_error=True)
k.LoadLibraryExW.argtypes = [w.LPCWSTR,w.HANDLE,w.DWORD]
k.LoadLibraryExW.restype = w.HMODULE
k.FreeLibrary.argtypes = [w.HMODULE]
k.EnumResourceNamesW.argtypes = [w.HMODULE,c.c_void_p,c.c_void_p,w.LPARAM]
k.EnumResourceLanguagesW.argtypes = [w.HMODULE,c.c_void_p,c.c_void_p,c.c_void_p,w.LPARAM]
k.FindResourceExW.argtypes = [w.HMODULE,c.c_void_p,c.c_void_p,w.WORD]
k.FindResourceExW.restype = w.HRSRC
k.SizeofResource.argtypes = [w.HMODULE,w.HRSRC]
k.SizeofResource.restype = w.DWORD
k.LoadResource.argtypes = [w.HMODULE,w.HRSRC]
k.LoadResource.restype = w.HGLOBAL
k.LockResource.argtypes = [w.HGLOBAL]
k.LockResource.restype = c.c_void_p
k.BeginUpdateResourceW.argtypes = [w.LPCWSTR,w.BOOL]
k.BeginUpdateResourceW.restype = w.HANDLE
k.UpdateResourceW.argtypes = [w.HANDLE,c.c_void_p,c.c_void_p,w.WORD,c.c_void_p,w.DWORD]
k.EndUpdateResourceW.argtypes = [w.HANDLE,w.BOOL]


def pointer(value):
    return c.c_void_p(value) if isinstance(value,int) else c.cast(c.c_wchar_p(value),c.c_void_p)


def preserve_web_payload(language_dll):
    if not ARCHIVE.exists():
        binary = SUITE.parent.parent.parent / 'VncServer/Core/winvnc.exe'
        handle = k.LoadLibraryExW(str(binary),None,0x22)  # resource/data only; never execute
        if not handle:
            raise c.WinError(c.get_last_error())
        records = []
        with zipfile.ZipFile(ARCHIVE,'w',zipfile.ZIP_DEFLATED) as output:
            for kind in ['JS',23]:  # original custom JS type and RT_HTML
                @c.WINFUNCTYPE(w.BOOL,w.HMODULE,c.c_void_p,c.c_void_p,w.LPARAM)
                def name_callback(module, resource_type, name, unused):
                    identity = name if name < 65536 else c.wstring_at(name)
                    @c.WINFUNCTYPE(w.BOOL,w.HMODULE,c.c_void_p,c.c_void_p,w.WORD,w.LPARAM)
                    def language_callback(module,resource_type,name,language,unused):
                        resource=k.FindResourceExW(module,resource_type,name,language)
                        size=k.SizeofResource(module,resource)
                        data=c.string_at(k.LockResource(k.LoadResource(module,resource)),size)
                        filename=str(len(records))+'.bin'
                        output.writestr(filename,data)
                        records.append({'type':kind,'name':identity,'language':language,
                                        'file':filename,'sha256':hashlib.sha256(data).hexdigest()})
                        return True
                    if not k.EnumResourceLanguagesW(module,resource_type,name,language_callback,0):
                        raise c.WinError(c.get_last_error())
                    return True
                if not k.EnumResourceNamesW(handle,pointer(kind),name_callback,0):
                    raise c.WinError(c.get_last_error())
            output.writestr('manifest.json',json.dumps(
                {'official_server_sha256':hashlib.sha256(binary.read_bytes()).hexdigest(),
                 'resources':records},indent=2))
        k.FreeLibrary(handle)
    update=k.BeginUpdateResourceW(str(language_dll),False)
    if not update:
        raise c.WinError(c.get_last_error())
    committed=False
    try:
        with zipfile.ZipFile(ARCHIVE) as archive:
            records=json.loads(archive.read('manifest.json'))['resources']
            for item in records:
                data=archive.read(item['file'])
                assert hashlib.sha256(data).hexdigest()==item['sha256']
                buffer=c.create_string_buffer(data)
                if not k.UpdateResourceW(update,pointer(item['type']),pointer(item['name']),
                                          item['language'],buffer,len(data)):
                    raise c.WinError(c.get_last_error())
        if not k.EndUpdateResourceW(update,False):
            raise c.WinError(c.get_last_error())
        committed=True
    finally:
        if not committed:k.EndUpdateResourceW(update,True)
    print('Preserved',len(records),'official Server web resources without modification.')
