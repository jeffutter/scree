import { captureScene } from '../../components/scene';

export default captureScene({
  id: 'worktrees',
  capture: 'worktrees',
  window: 'shopfront',
  seconds: 29.5,
  headlines: [
    { at: 0, title: 'Tickets <em>follow your worktree</em>', sub: 'Each git worktree gets its own list' },
    { at: 'wider', title: 'Zoom out <em>when you want to</em>', sub: 'Every worktree, or every project on your machine' },
    { at: 'sweep', title: 'It <em>cleans up</em> after itself', sub: 'Remove a worktree and its unfinished tickets are abandoned' },
  ],
});
