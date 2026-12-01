import { captureScene } from '../../components/scene';

export default captureScene({
  id: 'cli-list',
  capture: 'cli-list',
  window: 'shopfront',
  seconds: 6.5,
  headlines: [
    { at: 0, title: 'A <em>full command line</em>', sub: 'Every ticket, one command away' },
  ],
});
