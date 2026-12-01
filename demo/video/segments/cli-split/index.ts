import { defineSegment } from 'videowright';
import { type Capture, desktop, headline, loadCapture, play, terminal } from '../../components/stage';

let human: Capture;
let agent: Capture;
let host: HTMLElement;

export default defineSegment({
  id: 'cli-split',
  advances: [7.5],
  async mount(el) {
    [human, agent] = await Promise.all([loadCapture('cli-human'), loadCapture('cli-agent')]);
    host = el;
  },
  async play(ctx) {
    const stage = desktop(host);
    headline(stage, 'You get text. <em>Agents get JSON.</em>', 'Same command. Scree knows who is asking.');
    const left = terminal(stage, human, { x: 40, y: 300, title: 'You', delay: 150 });
    const right = terminal(stage, agent, { x: 976, y: 300, title: 'Your agent', delay: 300 });
    await play(ctx, 7.5, (t) => {
      left.show(t);
      right.show(t);
    });
  },
});
