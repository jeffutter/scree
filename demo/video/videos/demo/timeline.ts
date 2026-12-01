import '../../styles/signature/tokens.css';
import type { Timeline } from 'videowright';

const timeline: Timeline = {
  meta: { title: 'Scree demo' },
  segments: [
    { id: 'title' },
    { id: 'claude', transition: 'fade' },
    { id: 'cli-list', transition: 'fade' },
    { id: 'cli-split', transition: 'fade' },
    { id: 'cli-work', transition: 'fade' },
    { id: 'worktrees', transition: 'fade' },
    { id: 'ask', transition: 'fade' },
    { id: 'tui', transition: 'fade' },
    { id: 'herdr', transition: 'fade' },
    { id: 'close', transition: 'fade' },
  ],
};
export default timeline;
