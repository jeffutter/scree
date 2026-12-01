import { defineSegment } from 'videowright';
import { card, desktop } from '../../components/stage';

let host: HTMLElement;

export default defineSegment({
  id: 'close',
  advances: [6],
  mount(el) {
    host = el;
  },
  async play(ctx) {
    card(desktop(host), 'One binary. <em>One SQLite file.</em>', 'No server to run. Linux and macOS.', ['nix profile install github:jeffutter/scree', 'github.com/jeffutter/scree']);
    await ctx.hold(6000);
  },
});
