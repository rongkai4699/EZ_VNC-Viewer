"""Apply the reviewed Traditional Chinese resource catalog without changing IDs/layouts."""
from pathlib import Path
import collections
import json
import re
import sys

SUITE = Path(__file__).resolve().parents[1]
FORK = SUITE.parent / 'UltraVNC'
CATALOG = SUITE / 'NativeCore/zh-TW-resources.json'
QUOTED = re.compile(r'"((?:[^"\n]|"")*)"')
PLACEHOLDER = re.compile(r'%(?:\d+\$)?[-+ #0]*(?:\*|\d+)?(?:\.(?:\*|\d+))?(?:I64|I32|ll|hh|l|h|z|t|L|w)?[diuoxXfFeEgGaAcCsSpn]')


def records(text):
    dialog = ''
    table = False
    counts = collections.Counter()
    for index, line in enumerate(text.splitlines(keepends=True)):
        block = re.match(r'^(\w+)\s+(DIALOGEX|DIALOG|MENU)\b', line)
        if block:
            dialog = block[1]
        if line.strip() == 'STRINGTABLE':
            table = True
        elif line.strip() == 'END':
            table = False
        key = None
        if table:
            match = re.match(r'\s*(\w+)\s+"', line)
            if match:
                key = 'string:' + match[1]
        elif re.match(r'\s*CAPTION\s+"', line):
            key = 'caption:' + dialog
        elif re.match(r'\s*POPUP\s+"', line):
            counts[dialog + ':popup'] += 1
            key = f'popup:{dialog}:{counts[dialog + ":popup"]}'
        else:
            match = re.match(r'\s*(?:LTEXT|CTEXT|RTEXT|PUSHBUTTON|DEFPUSHBUTTON|GROUPBOX|CONTROL|MENUITEM)\s+"(?:[^"\n]|"")*"\s*,\s*(\w+)', line)
            if match:
                control = dialog + ':' + match[1]
                counts[control] += 1
                key = f'control:{control}:{counts[control]}'
        quoted = QUOTED.search(line)
        if key and quoted:
            yield index, key, quoted.span(1), quoted[1]


def parameters(text):
    return PLACEHOLDER.findall(text.replace('%%', ''))


if __name__ == '__main__':
    path = FORK / 'vncviewer/res/vncviewer.rc'
    text = path.read_text(encoding='utf-8-sig')
    catalog = json.loads(CATALOG.read_text(encoding='utf-8'))
    lines = text.splitlines(keepends=True)
    missing = []
    for index, key, (start, end), original in records(text):
        item = catalog.get(key)
        if not item:
            missing.append((key, original))
            continue
        if original not in (item['source'], item['translation']):
            raise ValueError('Resource changed since translation review: ' + key)
        if parameters(item['source']) != parameters(item['translation']):
            raise ValueError('Translation changed format parameters: ' + key)
        lines[index] = lines[index][:start] + item['translation'] + lines[index][end:]
    if missing:
        raise ValueError('Uncatalogued resource strings: ' + repr(missing))
    text = ''.join(lines).replace('LANGUAGE LANG_ENGLISH, SUBLANG_NEUTRAL',
                                 'LANGUAGE LANG_CHINESE, SUBLANG_CHINESE_TRADITIONAL')
    path.write_text(text, encoding='utf-8')
    print('Applied', len(catalog), 'reviewed resource strings; format parameters preserved.')
