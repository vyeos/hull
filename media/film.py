"""Films Hull and makes pictures and video of it. Windows, Python with Pillow, a Chromium browser; no other tools.

    python film.py shoot launch                  runs launch.film in target/release/hull.exe, into out/launch
    python film.py still launch 300 700          frames of compose.html#launch as PNG, to look at
    python film.py video launch hull-launch.mp4  all of it, with music
    python film.py loop launch launch.webp       a small silent one, for the README

Hull runs on a desktop of its own that is never shown, with settings of its own (out/appdata), so nothing on the
screen moves and nothing of this PC is in the film."""
import ctypes, functools, glob, http.server, json, os, shutil, struct, subprocess, sys, tempfile, threading, time
from concurrent.futures import ProcessPoolExecutor
from ctypes import wintypes as w

HERE = os.path.dirname(os.path.abspath(__file__))
OUT = os.path.join(HERE, 'out')
HULL = os.environ.get('HULL_EXE', os.path.join(HERE, '..', 'target', 'release', 'hull.exe'))
ENCODE = os.environ.get('HULL_ENCODE', os.path.join(HERE, 'encode', 'target', 'release'))
APPS = os.path.join(os.environ['LOCALAPPDATA'], 'Programs')
SETTINGS = '[takeover]\nenabled = false\n[dock]\nauto_hide = false\n'


class StartupInfo(ctypes.Structure):
    _fields_ = [('cb', w.DWORD), ('r', w.LPWSTR), ('desktop', w.LPWSTR), ('title', w.LPWSTR)] + [(f'd{i}', w.DWORD) for i in range(7)] + [
        ('flags', w.DWORD), ('show', w.WORD), ('r2', w.WORD), ('r3', ctypes.c_void_p), ('hin', w.HANDLE), ('hout', w.HANDLE), ('herr', w.HANDLE)]


class ProcessInfo(ctypes.Structure):
    _fields_ = [('process', w.HANDLE), ('thread', w.HANDLE), ('pid', w.DWORD), ('tid', w.DWORD)]


class Inherit(ctypes.Structure):
    _fields_ = [('n', w.DWORD), ('d', ctypes.c_void_p), ('i', w.BOOL)]


def png(f):
    from PIL import Image
    b = open(f, 'rb').read()
    size = struct.unpack('<II', b[:8])
    Image.frombuffer('RGBA', size, b[8:], 'raw', 'BGRa', 0, 1).save(f[:-3] + 'png', compress_level=1)
    os.remove(f)


def lines(name):
    for l in open(os.path.join(HERE, name), encoding='utf-8'):
        if l.startswith('include '):
            yield from lines(l.split()[1])
        else:
            yield l.replace('{apps}', APPS).replace('{here}', HERE)


def shoot(name):
    out = os.path.join(OUT, name)
    shutil.rmtree(out, ignore_errors=True)
    os.makedirs(os.path.join(OUT, 'appdata', 'Hull'), exist_ok=True)
    os.makedirs(out)
    script = os.path.join(out, 'script.film')
    open(script, 'w', encoding='utf-8').writelines(lines(name + '.film'))
    open(os.path.join(OUT, 'appdata', 'Hull', 'hull.toml'), 'w').write(SETTINGS)
    os.environ['APPDATA'] = os.path.join(OUT, 'appdata')
    k, u = ctypes.WinDLL('kernel32', use_last_error=True), ctypes.WinDLL('user32')
    u.CreateDesktopW.restype = k.CreateFileW.restype = w.HANDLE
    u.CreateDesktopW('HullFilm', None, None, 0, 0x10000000, None)
    log = k.CreateFileW(os.path.join(out, 'log.txt'), 0x40000000, 3, ctypes.byref(Inherit(ctypes.sizeof(Inherit), None, True)), 2, 0, None)
    si = StartupInfo(desktop='WinSta0\\HullFilm', flags=0x100, hout=log, herr=log)
    si.cb = ctypes.sizeof(si)
    pi = ProcessInfo()
    cmd = ctypes.create_unicode_buffer(f'"{os.path.abspath(HULL)}" --shots "{out}" film "{script}"')
    t = time.time()
    if not k.CreateProcessW(None, cmd, None, None, True, 0, None, HERE, ctypes.byref(si), ctypes.byref(pi)):
        sys.exit(f'Hull did not start ({ctypes.get_last_error()})')
    k.WaitForSingleObject(w.HANDLE(pi.process), 900000)
    raws = glob.glob(os.path.join(out, '*.raw'))
    print(len(raws), 'pictures in', round(time.time() - t), 's')
    with ProcessPoolExecutor(8) as e:
        list(e.map(png, raws, chunksize=8))


def browser():
    for p in (r'%LOCALAPPDATA%\BraveSoftware\Brave-Browser\Application\brave.exe', r'%ProgramFiles%\BraveSoftware\Brave-Browser\Application\brave.exe',
              r'%ProgramFiles%\Google\Chrome\Application\chrome.exe', r'%ProgramFiles(x86)%\Microsoft\Edge\Application\msedge.exe'):
        p = os.path.expandvars(p)
        if os.path.exists(p):
            return p
    sys.exit('no Chromium browser')


def compose(query, take):
    """Serves this folder to compose.html, whose frames come back as raw RGBA: take(number, width, height, bytes)."""
    done, seen, wrong = threading.Event(), set(), []

    class Handler(http.server.SimpleHTTPRequestHandler):
        # The registry may say otherwise, and a browser runs no script that is not called one.
        extensions_map = {'.js': 'text/javascript', '.html': 'text/html; charset=utf-8', '.png': 'image/png', '': 'application/octet-stream'}

        protocol_version = 'HTTP/1.1'

        def do_POST(self):
            b = self.rfile.read(int(self.headers['Content-Length']))
            if self.path == '/log':
                print(b.decode(), flush=True)
                if b.startswith(b"error"):
                    wrong.append(b.decode())
                    done.set()
            elif self.path == '/done':
                done.set()
            else:
                _, n, fw, fh = self.path.strip('/').split('/')
                # A frame that was sent again had arrived after all.
                if n not in seen:
                    seen.add(n)
                    take(int(n), int(fw), int(fh), b)
            self.send_response(200)
            self.send_header('Content-Length', '0')
            self.end_headers()

        def log_message(self, *a):
            pass

    s = http.server.ThreadingHTTPServer(('127.0.0.1', 0), functools.partial(Handler, directory=os.path.dirname(HERE)))
    threading.Thread(target=s.serve_forever, daemon=True).start()
    profile = tempfile.mkdtemp(prefix='hull-film-')
    p = subprocess.Popen([browser(), '--headless=new', '--hide-scrollbars', '--no-first-run', '--disable-extensions', '--force-color-profile=srgb', '--user-data-dir=' + profile,
                          f'http://127.0.0.1:{s.server_port}/media/compose.html?{query}'], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    while not done.wait(1):
        pass
    subprocess.run(['taskkill', '/T', '/F', '/PID', str(p.pid)], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    s.shutdown()
    shutil.rmtree(profile, ignore_errors=True)
    if wrong:
        sys.exit('the film stopped early: ' + wrong[0].splitlines()[0])


def still(name, frames):
    from PIL import Image
    os.makedirs(os.path.join(OUT, 'stills'), exist_ok=True)

    def take(n, fw, fh, b):
        Image.frombytes('RGBA', (fw, fh), b).convert('RGB').save(os.path.join(OUT, 'stills', f'{name}-{n:05}.png'))
    compose(f'film={name}&frames={",".join(frames)}&log', take)


def video(name, to):
    sound = os.path.join(OUT, 'music.wav')
    subprocess.run([os.path.join(ENCODE, 'music.exe'), sound], check=True)
    enc = []

    def take(n, fw, fh, b):
        if not enc:
            enc.append(subprocess.Popen([os.path.join(ENCODE, 'encode.exe'), os.path.abspath(to), str(fw), str(fh), '60', '22', sound], stdin=subprocess.PIPE))
        enc[0].stdin.write(b)
        if n % 120 == 0:
            print(n, flush=True)
    compose(f'film={name}', take)
    enc[0].stdin.close()
    enc[0].wait()


def loop(name, to):
    """A silent, smaller film that a README shows by itself: every third frame, as an animated WebP."""
    from PIL import Image
    all_ = []
    compose(f'film={name}&every=3', lambda n, fw, fh, b: all_.append(Image.frombytes('RGBA', (fw, fh), b).convert('RGB').resize((960, 540), Image.LANCZOS)))
    # It starts again by itself: the last fade to black is left out.
    all_ = all_[:-8]
    all_[0].save(to, save_all=True, append_images=all_[1:], duration=50, loop=0, quality=68, method=4, minimize_size=False)
    print(round(os.path.getsize(to) / 1e6, 1), 'MB')


if __name__ == '__main__':
    what, name, *rest = sys.argv[1:]
    {'shoot': lambda: shoot(name), 'still': lambda: still(name, rest), 'video': lambda: video(name, rest[0]), 'loop': lambda: loop(name, rest[0])}[what]()
