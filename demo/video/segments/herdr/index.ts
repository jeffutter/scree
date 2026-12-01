// The Herdr scene: screenshots of the real app (herdr/capture.py) with a drawn pointer that moves
// to each control before the next screenshot appears.
import { defineSegment } from 'videowright';
import { desktop, headline, play } from '../../components/stage';

// The window's size in the capture; click points are in these units.
const W = 1640, H = 810;

// Each screenshot, how long it shows, and where the pointer clicks to reach the next one.
const STATES: { shot: string; seconds: number; click?: [number, number] }[] = [
  { shot: 'terminal', seconds: 3.0, click: [1488, 24] }, // the Scree button
  { shot: 'panel', seconds: 3.2, click: [1358, 205] }, // the active ticket
  { shot: 'detail', seconds: 3.4, click: [1574, 24] }, // the Board button and its badge
  { shot: 'decisions', seconds: 2.4, click: [520, 135] }, // the question
  { shot: 'decision', seconds: 3.0, click: [1581, 747] }, // Answer
  { shot: 'answered', seconds: 2.2, click: [593, 74] }, // Tickets
  { shot: 'board', seconds: 4.0 },
];

const HEADLINES = [
  { at: 0, title: 'Built into <em>Herdr</em>', sub: 'Tickets beside your terminals and agents' },
  { at: 7.6, title: 'A badge shows <em>what needs you</em>', sub: 'Answer an agent without leaving the window' },
  { at: 17.2, title: 'Every project on <em>one board</em>', sub: 'See what is ready and what agents are doing' },
];

const SECONDS = STATES.reduce((sum, s) => sum + s.seconds, 0);
const MOVE = 0.9; // seconds the pointer travels before a click
const files = import.meta.glob<string>('../../captures/herdr/*.png', { eager: true, query: '?url', import: 'default' });

let images: HTMLImageElement[];
let host: HTMLElement;

export default defineSegment({
  id: 'herdr',
  advances: [21.2],
  async mount(el) {
    images = await Promise.all(STATES.map(async ({ shot }) => {
      const url = files[`../../captures/herdr/${shot}.png`];
      if (!url) throw new Error(`no Herdr screenshot "${shot}": run demo/video/capture.sh herdr`);
      const image = new Image();
      image.src = url;
      await image.decode();
      return image;
    }));
    host = el;
  },
  async play(ctx) {
    const stage = desktop(host);
    const window = document.createElement('div');
    window.style.cssText = `position:absolute;left:${(1920 - W) / 2}px;top:245px;width:${W}px;height:${H}px`;
    window.innerHTML = `
      <div style="position:absolute;inset:0;border-radius:16px;overflow:hidden;box-shadow:0 0 0 1px var(--color-border),0 30px 80px #0009">
        <canvas width="${images[0].naturalWidth}" height="${images[0].naturalHeight}" style="width:${W}px;height:${H}px;display:block"></canvas>
        ${['#f7768e', '#e3b341', '#57b98a'].map((c, i) => `<i style="position:absolute;left:${18 + i * 24}px;top:20px;width:14px;height:14px;border-radius:50%;background:${c}"></i>`).join('')}
      </div>
      <div data-ring style="position:absolute;width:56px;height:56px;margin:-28px;border-radius:50%;border:4px solid var(--color-accent);opacity:0"></div>
      <svg data-pointer width="40" height="40" viewBox="0 0 24 24" style="position:absolute;margin:-3px;filter:drop-shadow(0 3px 5px #000a)">
        <path d="M3 2l7 19 2.6-7.4L20 11z" fill="#fff" stroke="#0f1826" stroke-width="1.4" stroke-linejoin="round"/>
      </svg>`;
    stage.append(window);
    window.animate([{ opacity: 0, transform: 'scale(0.97)' }, { opacity: 1, transform: 'scale(1)' }],
      { duration: 600, delay: 150, easing: 'ease-out', fill: 'both' });
    const draw = (window.querySelector('canvas') as HTMLCanvasElement).getContext('2d') as CanvasRenderingContext2D;
    const pointer = window.querySelector('[data-pointer]') as SVGElement;
    const ring = window.querySelector('[data-ring]') as HTMLElement;

    let next = 0;
    await play(ctx, SECONDS, (t) => {
      while (next < HEADLINES.length && HEADLINES[next].at <= t) {
        headline(stage, HEADLINES[next].title, HEADLINES[next].sub);
        next++;
      }
      let i = 0, start = 0;
      while (i + 1 < STATES.length && t >= start + STATES[i].seconds) start += STATES[i++].seconds;
      const since = t - start;
      // Crossfade from the previous screenshot just after a click.
      const fade = i === 0 ? 1 : Math.min(1, since / 0.18);
      draw.globalAlpha = 1;
      if (fade < 1) draw.drawImage(images[i - 1], 0, 0);
      draw.globalAlpha = fade;
      draw.drawImage(images[i], 0, 0);

      // The pointer rests where it last clicked, then eases to the next control.
      const from = i === 0 ? [W * 0.55, H * 0.6] : (STATES[i - 1].click as [number, number]);
      const to = STATES[i].click ?? [from[0] + 140, from[1] + 220];
      const arrive = STATES[i].click ? STATES[i].seconds - 0.25 : 1.2;
      const p = Math.min(1, Math.max(0, (since - (arrive - MOVE)) / MOVE));
      const e = p < 0.5 ? 4 * p ** 3 : 1 - (-2 * p + 2) ** 3 / 2;
      pointer.style.left = `${from[0] + (to[0] - from[0]) * e}px`;
      pointer.style.top = `${from[1] + (to[1] - from[1]) * e}px`;

      // A ring at the click, spanning the change of screenshot.
      const click = i > 0 && since < 0.25 ? { at: from, age: since + 0.25 }
        : STATES[i].click && since >= arrive ? { at: to, age: since - arrive } : null;
      ring.style.opacity = click ? String(1 - click.age / 0.5) : '0';
      if (click) {
        ring.style.left = `${click.at[0]}px`;
        ring.style.top = `${click.at[1]}px`;
        ring.style.transform = `scale(${0.35 + click.age * 1.5})`;
      }
    });
  },
});
