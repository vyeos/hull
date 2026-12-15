// The launch video: what is on at each of its frames (60 a second; the music has a beat every 30).
export default function ({ g, b, W, H, at, inOut, inn, mix, desktop, stage, soft, hull, words, camera, look, dim, shade, logo, face }) {
  const INTRO = 240, LEAD = 61;          // frames before the desktop shows; Hull's own before that
  const CUT = 1170, END = 1480;          // the numbers start; the end (of the desktop's frames)
  const wins = [[3, [1180, 190, 1420, 886]], [0, [300, 330, 1360, 898]]];
  // The camera, in the desktop's frames.
  const cam = [[0, 1440, 810, 1.0], [112, 1440, 690, 1.17, 44], [262, 1440, 810, 1, 40], [296, 2160, 560, 1.36, 44], [462, 1440, 360, 1.6, 40], [586, 1440, 810, 1, 40]];
  const NAMES = [[630, 'Harbour'], [660, 'Ember'], [690, 'Nocturne'], [720, 'Phosphor'], [750, 'Monolith'], [780, 'Broadsheet'], [810, 'Orchard'], [840, 'Sorbet']];

  function line(f, a, n, text, sub) {
    const t = at(f, a, 16), o = 1 - at(f, a + n - 7, 7, inn);
    if (f < a || f >= a + n) return;
    g.save(); g.globalAlpha = t * o; g.textAlign = 'center'; g.letterSpacing = '-2.6px'; g.font = face(112, 650); g.fillStyle = '#fff';
    g.translate(W / 2, H / 2 + 34); const s = mix(1.06, 1, t) + (f - a) * .0003; g.scale(s, s);
    const [x, y] = [g.measureText(text).width, g.measureText(sub).width], left = -(x + y) / 2;
    g.textAlign = 'left'; g.fillStyle = '#8b8b98'; g.fillText(text, left, 0); g.fillStyle = '#fff'; g.fillText(sub, left + x, 0); g.restore();
  }

  async function draw(v) {
    const f = v - INTRO;
    g.fillStyle = '#08080c'; g.fillRect(0, 0, W, H);
    if (f < 0) {
      line(v, 12, 63, 'Windows gives you ', 'a taskbar.');
      line(v, 75, 60, 'macOS gives you ', 'a dock.');
      line(v, 135, 66, 'Linux gives you ', 'homework.');
      return;
    }
    if (f < CUT) {
      // ---- the desktop
      const n = f + LEAD;
      await desktop('two', wins);
      b.globalAlpha = 1; b.drawImage(stage(), 0, 0);
      const enter = at(f, 26, 50);
      await hull(b, n, w => w === 'HullTopbar' || w === 'HullIsland' ? [0, -110 * (1 - enter), enter > 0 ? 1 : 0] : w === 'HullTaskbar' && f < 110 ? [0, 150 * (1 - enter), enter > 0 ? 1 : 0] : [0, 0, 1]);
      look(camera(cam, f));
      // ---- words
      if (f < 112) {
        const o = 1 - at(f, 62, 34, inOut);
        dim(.62 * o);
        const t = at(f, 0, 34), up = at(f, 60, 26, inn);
        g.save(); g.globalAlpha = t * (1 - up); g.translate(W / 2, H / 2 - 70 - up * 40); const s = mix(.82, 1, t); g.scale(s, s); g.drawImage(logo, -100, -110, 200, 200); g.restore();
        words([['Meet Hull.', '#fff', 128]], W / 2, H / 2 + 170, f, 6, 72, { align: 'center' });
        if (f < 8) dim(1 - f / 8, '255,255,255');
      }
      const cap = (a, z, rows, side, x, y, opt) => { if (f < a || f > z) return; shade(side, at(f, a, 24) * (1 - at(f, z - 14, 14))); words(rows, x, y, f, a, z, opt); };
      cap(122, 264, [['One box for everything.', '#fff', 92]], 'bottom', W / 2, 1000, { align: 'center' });
      cap(304, 470, ['Quick settings.', 'Actually quick.'], 'left', 110, 520, { size: 104 });
      cap(484, 588, ['Notifications', 'that know their place.'], 'bottom', 110, 850, { size: 96 });
      if (f >= 600 && f < 870) {
        shade('left', at(f, 600, 20) * (1 - at(f, 858, 12)) * (f >= 780 && f < 870 ? .75 : .9));
        words([['Nine looks.', '#c9c9d6', 46, 500]], 114, 440, f, 602, 868);
        const k = NAMES.findLast(([a]) => f >= a) ?? [604, 'Studio'], next = NAMES.find(([a]) => a > f)?.[0] ?? 870;
        const t = at(f, k[0], 12);
        g.save(); g.globalAlpha = t; g.font = face(150, 680); g.letterSpacing = '-4px'; g.fillStyle = '#fff'; g.shadowColor = 'rgba(0,0,0,.6)'; g.shadowBlur = 40; g.fillText(k[1], 106, 590 + (1 - t) * 26); g.restore();
      }
      if (f >= 870 && f < 1074) {
        const a = at(f, 872, 20) * (1 - at(f, 1060, 14, inn));
        const s = g.createRadialGradient(W / 2, 540, 0, W / 2, 540, 1000); s.addColorStop(0, `rgba(6,6,14,${.82 * a})`); s.addColorStop(.5, `rgba(6,6,14,${.66 * a})`); s.addColorStop(.85, 'rgba(6,6,14,0)'); g.fillStyle = s; g.fillRect(0, 0, W, H);
        words([['Left. Right. Top. Bottom.', '#fff', 118], ['Put it where you like it.', '#c9c9d6', 50, 500]], W / 2, 520, f, 874, 1074, { align: 'center' });
      }
      return;
    }
    // ---- numbers, then the name
    const e = f - CUT;
    g.globalAlpha = 1;
    const punch = (a, n, big, small) => {
      if (e < a || e >= a + n) return;
      const t = at(e, a, 14), o = 1 - at(e, a + n - 6, 6, inn);
      g.save(); g.globalAlpha = t * o; g.textAlign = 'center'; g.translate(W / 2, H / 2 + 40); const s = mix(1.12, 1, t); g.scale(s, s);
      g.font = face(230, 700); g.letterSpacing = '-8px'; g.fillStyle = '#fff'; g.fillText(big, 0, 10); g.font = face(50, 500); g.letterSpacing = '-.8px'; g.fillStyle = '#9b9baa'; g.fillText(small, 0, 100); g.restore();
    };
    punch(0, 30, '3.5 MB', 'The whole shell.');
    punch(30, 30, 'Rust', 'All of it.');
    punch(60, 30, '0% Electron', 'You can feel it.');
    punch(90, 30, '0 telemetry', 'It never calls home.');
    if (e >= 120) {
      const t = at(e, 120, 34), z = 1.06 - .05 * at(e, 120, 160);
      g.save(); g.globalAlpha = .5 * t; g.translate(W / 2, H / 2); g.scale(z, z); g.filter = 'brightness(.55)'; g.drawImage(soft, -W / 2, -H / 2, W, H); g.restore();
      g.save(); g.globalAlpha = t; g.translate(W / 2, 360); const s = mix(.8, 1, t); g.scale(s, s); g.drawImage(logo, -110, -110, 220, 220); g.restore();
      words([['Hull 1.0', '#fff', 150, 700], ['Your desktop. Rebuilt.', '#e6e6ee', 58, 500]], W / 2, 640, e, 126, 999, { align: 'center' });
      words([['Free and open source, for Windows 11', '#b4b4c2', 38, 500], ['github.com/vyeos/hull', '#fff', 44, 600]], W / 2, 880, e, 146, 999, { align: 'center', gap: 1.5 });
    }
    const last = END - 1 - f; if (last < 24) dim(1 - last / 24, '0,0,0');
  }
  return { frames: INTRO + END, draw };
}
