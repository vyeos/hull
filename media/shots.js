// The README's pictures: each number is one picture of shots.film.
export default function ({ g, b, W, H, SW, SH, desktop, stage, hull, look, face }) {
  const wins = [[3, [1180, 190, 1420, 886]], [0, [300, 330, 1360, 898]]];
  const LEAD = 1;
  async function scene(n, w = wins, key = 'two') {
    await desktop(key, w);
    b.globalAlpha = 1; b.drawImage(stage(), 0, 0);
    await hull(b, n + LEAD);
  }
  // number: [frame, what of the screen]
  const WHOLE = [SW / 2, SH / 2, 1];
  async function draw(k) {
    if (k === 1000) {                         // the themes, six at a time, each half a screen
      const names = [[335, 'Harbour'], [385, 'Ember'], [435, 'Phosphor'], [485, 'Broadsheet'], [535, 'Nocturne'], [585, 'Sorbet']];
      g.fillStyle = '#0b0b10'; g.fillRect(0, 0, W, H);
      for (const [i, [f, name]] of names.entries()) {
        await scene(f);
        const w = 632, h = 532, x = 4 + (i % 3) * (w + 8), y = 4 + (i / 3 | 0) * (h + 8);
        g.save(); g.beginPath(); g.roundRect(x, y, w, h, 14); g.clip();
        const s = 0.62; g.imageSmoothingQuality = 'high';
        g.drawImage(b.canvas, SW - w / s, 0, w / s, h / s, x, y, w, h);
        const t = g.createLinearGradient(0, y + h - 130, 0, y + h); t.addColorStop(0, 'rgba(0,0,0,0)'); t.addColorStop(1, 'rgba(0,0,0,.7)'); g.fillStyle = t; g.fillRect(x, y + h - 130, w, 130);
        g.font = face(40, 650); g.letterSpacing = '-.8px'; g.fillStyle = '#fff'; g.fillText(name, x + 26, y + h - 28); g.restore();
      }
      return;
    }
    await scene(k);
    look(WHOLE);
  }
  return { frames: 0, draw };
}
