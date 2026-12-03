"""Original vector-native icons; Pillow is used only when regenerating assets."""
from pathlib import Path
from PIL import Image,ImageDraw
import json
SUITE=Path(__file__).resolve().parents[1];OUT=SUITE/'assets/icons';OUT.mkdir(parents=True,exist_ok=True)
SIZES=[16,20,24,32,48,64,128,256]
def artwork(role,disabled=False):
    accent,edge,plate=('#925ee8','#ba9bee','#261a3b') if role=='viewer' else ('#b57336','#ecc493','#38271a')
    if disabled:accent,edge,plate='#796884','#a99cb2','#29232f'
    ink='#fffaf3';ops=[]
    def poly(g,c):ops.append(('polygon',g,c,0))
    def rect(g,c):ops.append(('rect',g,c,0))
    def line(g,c,w):ops.append(('line',g,c,w))
    poly([(12,12),(226,12),(244,30),(244,244),(12,244)],plate)
    poly([(12,12),(226,12),(244,30),(244,47),(12,47)],accent);line([(12,48),(244,48)],edge,3)
    bottom=165 if role=='viewer' else 153
    line([(40,63),(212,63),(212,bottom),(40,bottom),(40,63)],ink,10)
    if role=='viewer':line([(126,166),(126,196)],ink,10);line([(86,198),(166,198)],ink,10)
    else:
        for y in [177,207]:
            rect((45,y,207,y+20),ink);rect((56,y+6,64,y+14),accent);rect((76,y+7,187,y+13),plate)
    y=87 if role=='viewer' else 79
    line([(65,y),(79,y+43),(94,y)],ink,9);line([(108,y+43),(108,y),(137,y+43),(137,y)],ink,9)
    line([(188,y),(156,y),(156,y+43),(188,y+43)],ink,9)
    if role=='viewer':
        cursor=[(170,135),(170,220),(189,201),(205,231),(222,222),(206,193),(233,190)]
        line(cursor+[cursor[0]],plate,10);poly(cursor,ink)
    return ops
def render(ops,size):
    s=size/32;im=Image.new('RGBA',(size*8,size*8),(0,0,0,0));d=ImageDraw.Draw(im)
    for kind,g,c,w in ops:
        if kind=='rect':d.rectangle(tuple(round(v*s) for v in g),fill=c)
        else:
            points=[(round(x*s),round(y*s)) for x,y in g]
            if kind=='polygon':d.polygon(points,fill=c)
            else:d.line(points,fill=c,width=max(1,round(w*s)),joint='curve')
    return im.resize((size,size),Image.Resampling.LANCZOS)
def svg(ops,title):
    lines=[f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 256 256"><title>{title}</title>']
    for kind,g,c,w in ops:
        if kind=='rect':
            x,y,x2,y2=g;lines.append(f'<rect x="{x}" y="{y}" width="{x2-x}" height="{y2-y}" fill="{c}"/>')
        else:
            points=' '.join(f'{x},{y}' for x,y in g)
            lines.append(f'<polygon points="{points}" fill="{c}"/>' if kind=='polygon' else f'<polyline points="{points}" fill="none" stroke="{c}" stroke-width="{w}" stroke-linejoin="round"/>')
    return '\n'.join(lines+['</svg>'])+'\n'
for role,disabled in [('viewer',False),('server',False),('viewer',True)]:
    name=role+('-disabled' if disabled else '');ops=artwork(role,disabled);im=render(ops,256)
    (OUT/f'{name}.svg').write_text(svg(ops,'VNC '+role.title()),encoding='utf8')
    im.save(OUT/f'{name}.png');im.save(OUT/f'{name}.ico',sizes=[(n,n) for n in SIZES],bitmap_format='png')
(OUT/'manifest.json').write_text(json.dumps({'sizes':SIZES,'design':'Original VNC monitor; Viewer cursor / Server host rack',
    'viewer_palette':['#925ee8','#ba9bee','#261a3b'],'server_palette':['#b57336','#ecc493','#38271a'],'source':'tools/generate_icons.py and editable SVG files'},indent=2)+'\n')
preview=Image.new('RGB',(576,332),'#11151c')
for x,role in [(24,'viewer'),(296,'server')]:
    im=render(artwork(role),256);preview.paste(im,(x,8),im)
    for n in [16,24,32,48]:
        im=render(artwork(role),n);preview.paste(im,(x,276),im);x+=n+10
folder=SUITE.parent/'NativeBuild/IconPreview';folder.mkdir(parents=True,exist_ok=True);preview.save(folder/'icons.png')
print('Generated original SVG/PNG artwork and 8-size ICO resources.')
