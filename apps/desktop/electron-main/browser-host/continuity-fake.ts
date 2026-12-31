/** Browser command tests supply no native web contents or user profile. */
export class BrowserContinuity {
  forms = { request: () => undefined, sensitive: () => false };
  sites = { active: false, paused: () => false };
  accounts = {
    protected: async () => false,
    debugBlocked: async () => false,
    revoke: () => undefined,
  };
  tabs = {
    prepare: async () => undefined,
    resume: async () => 'live',
    highWater: () => 0,
    regrant: () => undefined,
    needsHandoff: () => false,
    request: () => undefined,
    commit: async () => undefined,
    closeGroup: async () => undefined,
  };
  created() {}
  gone() {}
}
