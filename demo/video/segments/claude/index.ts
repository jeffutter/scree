import { captureScene } from '../../components/scene';

export default captureScene({
  id: 'claude',
  capture: 'claude',
  window: 'Claude Code',
  seconds: 16.5,
  headlines: [
    { at: 0, title: 'Ask your agent. <em>It already knows scree.</em>', sub: 'Scree writes the skill that teaches it' },
    { at: 7.9, title: 'It reads the backlog and <em>files the work</em>', sub: 'New tickets start as drafts for you to approve' },
  ],
});
