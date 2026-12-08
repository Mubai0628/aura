import type { AgentProfile } from '@aura/contracts/generated';

/** What a session is called on the canvas; one without a title yet reads as in the sidebar. */
export const sessionName = (profile: Pick<AgentProfile, 'name'> | undefined) =>
  profile?.name.trim() || '新会话';
