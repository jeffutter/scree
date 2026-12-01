import { captureScene } from '../../components/scene';

export default captureScene({
  id: 'tui',
  capture: 'tui',
  window: 'scree tui',
  seconds: 22,
  headlines: [
    { at: 0, title: 'A <em>terminal UI</em> for you', sub: 'Board, ticket detail and list, all from the keyboard' },
    { at: 10.2, title: 'Answer in <em>two keys</em>', sub: 'Accept the recommendation, or write your own' },
    { at: 15.7, title: 'The board <em>updates live</em>', sub: 'An agent claims the unblocked ticket on its own' },
  ],
});
