"""Apply reviewed zh-TW resources and Unicode UI literals; keep protocol/log text."""
import json
import re
from pathlib import Path
from localize_resources import SUITE, FORK, CATALOG, parameters

overrides = json.loads((SUITE / 'NativeCore/zh-TW-overrides.json').read_text(encoding='utf-8'))
catalog = json.loads(CATALOG.read_text(encoding='utf-8'))
for item in catalog.values():
    if item['source'] in overrides:
        item['translation'] = overrides[item['source']]
CATALOG.write_text(json.dumps(catalog, ensure_ascii=False, indent=2), encoding='utf-8')
translations = {item['source']: item['translation'] for item in catalog.values()
                if item['source'] != item['translation'] and re.search(r'[A-Za-z]', item['source'])}
translations.update(overrides)
for source, translated in translations.items():
    if parameters(source) != parameters(translated):
        raise ValueError('Changed printf parameters: ' + source)

# Preserve shell shortcut identifiers, path components, protocol data and
# diagnostic logs. They are not interface commands or labels.
for name in ['My Documents', 'Desktop', 'Network Favorites',
             '[ My Documents ]', '[ Desktop ]', '[ Network Favorites ]']:
    translations.pop(name, None)
token = re.compile(r'(?P<prefix>L|_T\()"(?P<body>(?:\\.|[^"\\])*)"')
files = ['AboutBox.cpp', 'AuthDialog.cpp', 'ClientConnection.cpp',
         'ClientConnectionFile.cpp', 'ClientConnectionRSAAES.cpp',
         'ClientConnectionTLS.cpp', 'ClientConnectionTight.cpp',
         'ClientConnectionZlib.cpp', 'FileTransfer.cpp', 'FullScreenTitleBar.cpp',
         'SessionDialog.cpp', 'sessiondialogLoadSave.cpp', 'Snapshot.cpp',
         'TextChat.cpp', 'VNCOptions.cpp', 'display.cpp']
changed = 0
for name in files:
    path = FORK / 'vncviewer' / name
    output = []
    diagnostic = False
    for line in path.read_text(encoding='utf-8-sig').splitlines(keepends=True):
        if re.search(r'vnclog\.Print|OutputDebugString|MZ_DEBUG|_RPT|fprintf', line):
            diagnostic = True
        if diagnostic or line.lstrip().startswith('//'):
            output.append(line)
            if ';' in line:
                diagnostic = False
            continue
        def replace(match):
            global changed
            body = match['body']
            if body in translations:
                changed += 1
                return match['prefix'] + '"' + translations[body].replace('"', r'\"') + '"'
            return match[0]
        output.append(token.sub(replace, line))
    path.write_text(''.join(output), encoding='utf-8')

# Only error/information display uses this helper, never editable values,
# file names, host names, clipboard contents or protocol messages.
pairs = []
for source, translated in sorted(translations.items(), key=lambda item: -len(item[0])):
    if not source or source == translated:
        continue
    escape = lambda s: s.replace('"', r'\"')
    pairs.append('        {L"' + escape(source) + '", L"' + escape(translated) + '"},')
header = r'''// VNC Desktop Suite Traditional Chinese UI catalog. GPL-3.0-or-later.
#pragma once
#include <string>
#include <cwchar>
#include <utility>
#include <sstream>
inline std::wstring SuiteZhMessage(const wchar_t* input)
{
    std::wstring text = input ? input : L"";
    static const std::pair<const wchar_t*,const wchar_t*> messages[] = {
''' + '\n'.join(pairs) + r'''
    };
    for (const auto& item : messages)
        if (text == item.first) return item.second;
    std::wistringstream inputLines(text);
    std::wstring result, line;
    while (std::getline(inputLines, line)) {
        if (!line.empty() && line.back() == L'\r') line.pop_back();
        size_t start = line.find_first_not_of(L" \t-");
        if (start == std::wstring::npos) start = 0;
        std::wstring body = line.substr(start);
        bool translated = false;
        for (const auto& item : messages) {
            if (body == item.first) {
                line = line.substr(0, start) + item.second;
                translated = true; break;
            }
        }
        // External server/OS details are data. Preserve their exact text,
        // including file names, instead of replacing arbitrary substrings.
        if (!translated && !body.empty()) {
            bool chinese = false;
            for (wchar_t character : body)
                if (character >= 0x3400 && character <= 0x9fff) { chinese = true; break; }
            if (!chinese) line = L"詳細訊息：" + line;
        }
        if (!result.empty()) result += L"\r\n";
        result += line;
    }
    return result;
}
'''
(FORK / 'vncviewer/SuiteZhTW.h').write_text(header, encoding='utf-8')
print('Localized Unicode UI literals:', changed, '; generated display catalog entries:', len(pairs))
