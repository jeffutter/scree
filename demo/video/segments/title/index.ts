import { defineSegment } from 'videowright';
import { card, desktop } from '../../components/stage';

let host: HTMLElement;

export default defineSegment({
  id: 'title',
  advances: [5],
  mount(el) {
    host = el;
  },
  async play(ctx) {
    card(desktop(host), '<em>Scree</em>', 'Tickets for you and your coding agents', []);
    await ctx.hold(5000);
  },
});
