import { captureScene } from '../../components/scene';

export default captureScene({
  id: 'cli-work',
  capture: 'cli-work',
  window: 'agent session',
  seconds: 14,
  headlines: [
    { at: 0, title: 'Agents <em>claim</em>, <em>prove</em> and <em>finish</em>', sub: 'Claims are atomic, so many agents can share one repo' },
  ],
});
