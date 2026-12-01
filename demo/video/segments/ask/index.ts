import { captureScene } from '../../components/scene';

export default captureScene({
  id: 'ask',
  capture: 'ask',
  window: 'agent session',
  seconds: 9.5,
  headlines: [
    { at: 0, title: 'Agents ask. <em>You decide.</em>', sub: 'A question blocks its ticket until a human answers' },
  ],
});
