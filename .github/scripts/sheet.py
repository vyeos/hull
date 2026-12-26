import base64, io, os, sys
from PIL import Image
def sheet(name, names, width=1920, scale=1.0):
    ims = [Image.open(f'shots/{n}.bmp').convert('RGB') for n in names if os.path.exists(f'shots/{n}.bmp')]
    if scale != 1.0: ims = [i.resize((int(i.width*scale), int(i.height*scale)), Image.LANCZOS) for i in ims]
    rows, cur, w = [], [], 0
    for i in ims:
        if cur and w + i.width > width: rows.append(cur); cur, w = [], 0
        cur.append(i); w += i.width + 8
    rows.append(cur)
    o = Image.new('RGB', (max(sum(i.width+8 for i in r) for r in rows), sum(max(i.height for i in r)+8 for r in rows)), (60,60,70))
    y = 0
    for r in rows:
        x = 0
        for i in r: o.paste(i, (x, y)); x += i.width + 8
        y += max(i.height for i in r) + 8
    b = io.BytesIO(); o.save(b, 'WEBP', quality=82)
    t = base64.b64encode(b.getvalue()).decode()
    for k in range(0, len(t), 4000): print(f'IMG {name} {t[k:k+4000]}')
e = 'extras-'
sheet('a', [e+'bar-s', e+'bar-m', e+'bar-l', e+'islands-l', e+'controls-l', e+'dock', e+'dock-left'] + [e+f'control-{i}' for i in (1,2,3,4)])
sheet('b', [e+'page-'+p for p in ('screens','load','weather','timer','todo','limits')] + [e+'calendar', e+'screenshot-card', e+'islands-m-island', e+'screenshot-edit'])
ids = 'studio wallpaper harbour nocturne ember phosphor monolith porcelain broadsheet sorbet'.split()
sheet('c', ['theme-%s-screen' % i for i in ids], 1700)
sheet('d', ['theme-studio-settings', 'settings-extras-1', 'settings-use-item-size', 'layout-dock-left', 'settings-look-2'], 1900)
