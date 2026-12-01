// A scene that plays one terminal capture under headlines that change at set times.
import { defineSegment, type Segment } from 'videowright';
import { type Capture, desktop, headline, loadCapture, play, terminal } from './stage';

export interface Headline {
  /** Seconds into the scene, or the name of a mark in the capture. */
  at: number | string;
  title: string;
  sub: string;
}

export function captureScene(spec: {
  id: string;
  capture: string;
  window: string;
  seconds: number;
  headlines: Headline[];
}): Segment {
  let capture: Capture;
  let host: HTMLElement;
  return defineSegment({
    id: spec.id,
    advances: [spec.seconds],
    async mount(el) {
      capture = await loadCapture(spec.capture);
      host = el;
    },
    async play(ctx) {
      const stage = desktop(host);
      const term = terminal(stage, capture, { y: 262, title: spec.window, delay: 150 });
      const times = spec.headlines.map(({ at }) => {
        const seconds = typeof at === 'number' ? at : capture.marks[at];
        if (seconds === undefined) throw new Error(`capture "${spec.capture}" has no mark "${at}"`);
        return seconds;
      });
      let next = 0;
      await play(ctx, spec.seconds, (t) => {
        while (next < spec.headlines.length && times[next] <= t) {
          headline(stage, spec.headlines[next].title, spec.headlines[next].sub);
          next++;
        }
        term.show(t);
      });
    },
  });
}
