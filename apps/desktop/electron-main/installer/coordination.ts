import type { ExitAnswer, ExitQuestion } from '../../shared/installer-exit.js';

export type Request = {
  id: string;
  action: 'repair' | 'install';
  version: string;
  phase: 'inspect' | 'intent' | 'save' | 'commit' | 'abort';
};

export type Block = ExitAnswer['result'] | 'browser' | 'window' | 'core' | 'changed' | 'process';
export type Report = {
  result: Block;
  windows: number;
  drafts: number;
  work: number;
  waiting: number;
};

export interface Participant {
  key: string;
  approve(request: Request, signal: AbortSignal): Promise<boolean>;
  ask(question: ExitQuestion, signal: AbortSignal): Promise<ExitAnswer>;
  resume(id: string): void;
}
export type CoreStep = 'inspect' | 'begin' | 'seal' | 'commit' | 'abort';
export interface ExitPorts {
  windows(): Participant[];
  core(id: string, step: CoreStep): Promise<Pick<Report, 'result' | 'work' | 'waiting'>>;
  browser(signal: AbortSignal): Promise<void>;
  flush(): Promise<void>;
  finish(): Promise<void>;
  quit(): void;
  log(phase: string, result: Block): void;
}

type Active = {
  request: Request;
  windows: Participant[];
  controller: AbortController;
  report: Report;
  timeout: ReturnType<typeof setTimeout>;
  last: Promise<Report>;
};

export const refused = (result: Block): Report => ({
  result,
  windows: 0,
  drafts: 0,
  work: 0,
  waiting: 0,
});
const sequence = ['inspect', 'intent', 'save', 'commit'];

export function parseRequest(value: unknown): Request | undefined {
  if (!value || typeof value !== 'object' || Object.keys(value).length !== 4) return;
  const { id, phase, action, version } = value as Partial<Request>;
  if (
    typeof id !== 'string' ||
    !/^[a-f0-9]{32}$/u.test(id) ||
    (action !== 'install' && action !== 'repair') ||
    typeof version !== 'string' ||
    !/^[0-9]{1,9}(?:\.[0-9]{1,9}){2}$/u.test(version) ||
    !phase ||
    ![...sequence, 'abort'].includes(phase)
  )
    return;
  return { id, action, version, phase };
}

export class ExitCoordinator {
  private active: Active | undefined;
  private readonly completed = new Map<string, Report>();
  private committing = false;

  constructor(private readonly ports: ExitPorts) {}

  get preparing(): boolean {
    return !!this.active && this.active.request.phase !== 'inspect';
  }

  request(request: Request): Promise<Report> {
    const { id, phase } = request;
    const previous = this.completed.get(id);
    if (previous) return Promise.resolve(previous);
    if (phase === 'abort') return this.cancel(id);
    let current = this.active;
    if (current) {
      const last = current.request;
      if (last.id !== id || last.version !== request.version || last.action !== request.action)
        return Promise.resolve(refused('busy'));
      if (last.phase === phase) return current.last;
      if (sequence.indexOf(phase) !== sequence.indexOf(last.phase) + 1)
        return Promise.resolve(refused('changed'));
    } else {
      if (phase !== 'inspect') return Promise.resolve(refused('changed'));
      const windows = this.ports.windows();
      if (!windows.length) return Promise.resolve(refused('window'));
      current = {
        request,
        windows,
        controller: new AbortController(),
        report: { ...refused('ok'), windows: windows.length },
        last: Promise.resolve(refused('ok')),
        timeout: setTimeout(() => void this.cancel(id), 120_000),
      };
      this.active = current;
    }
    const active = current;
    active.request = request;
    active.last = active.last.then(async () => {
      if (this.active !== active) return refused('cancelled');
      let result: Block;
      try {
        result = await this.step(active, request);
      } catch {
        result = 'failed';
      }
      if (this.active !== active) return refused('cancelled');
      this.ports.log(phase, result);
      if (result !== 'ok') {
        this.committing = false;
        return this.cancel(id, result);
      }
      if (phase === 'commit') {
        this.end(active, active.report);
        // Let the authenticated helper deliver its receipt. It receives no replacement authority.
        this.ports.quit();
      }
      return { ...active.report };
    });
    return active.last;
  }

  async cancel(id = this.active?.request.id, reason: Block = 'cancelled'): Promise<Report> {
    const active = this.active;
    if (active && active.request.id === id && !this.committing) {
      this.end(active, refused(reason));
      active.controller.abort();
      if (active.request.phase !== 'inspect') {
        for (const item of active.windows) item.resume(active.request.id);
        await this.ports.core(active.request.id, 'abort').catch(() => undefined);
      }
      this.ports.log('abort', reason);
    }
    return refused(reason);
  }

  private end(active: Active, report: Report) {
    this.active = undefined;
    clearTimeout(active.timeout);
    if (this.completed.size >= 64) this.completed.delete(this.completed.keys().next().value!);
    this.completed.set(active.request.id, report);
  }

  private async step(active: Active, request: Request): Promise<Block> {
    const {
      controller: { signal },
      windows,
    } = active;
    const { id, phase } = request;
    const live = () => {
      const current = this.ports.windows();
      return (
        !signal.aborted &&
        current.length === windows.length &&
        current.every((item, i) => item.key === windows[i]?.key)
      );
    };
    if (!live()) return 'changed';
    const ask = async (question: ExitQuestion['phase']) => {
      const answers = await Promise.all(
        windows.map((item) => item.ask({ id, phase: question }, signal)),
      );
      active.report.drafts = answers.reduce((count, answer) => count + answer.drafts, 0);
      return answers.find(({ result }) => result !== 'ok')?.result ?? 'ok';
    };
    if (phase === 'inspect') {
      const core = await this.ports.core(id, phase);
      active.report.work = core.work;
      active.report.waiting = core.waiting;
      return core.result === 'ok' && live() ? ask('inspect') : 'core';
    }
    if (phase === 'intent') {
      const core = await this.ports.core(id, 'begin');
      if (core.result !== 'ok') return core.result;
      if (!live()) return 'changed';
      const allowed = await ask('intent');
      if (allowed !== 'ok') return allowed;
      for (const item of windows) {
        if (!live() || !(await item.approve(request, signal))) return 'cancelled';
      }
      return live() ? 'ok' : 'changed';
    }
    if (phase === 'save') {
      const saved = await ask('save');
      if (saved !== 'ok') return saved;
      if (!live()) return 'changed';
      const core = await this.ports.core(id, 'seal');
      if (core.result !== 'ok') return core.result;
      if (!live()) return 'changed';
      const flushed = await ask('seal');
      if (flushed !== 'ok') return flushed;
      if (!live()) return 'changed';
      try {
        await this.ports.browser(signal);
      } catch {
        return 'browser';
      }
      if (!live()) return 'changed';
      try {
        await this.ports.flush();
      } catch {
        return 'window';
      }
      return live() ? 'ok' : 'changed';
    }
    if (phase !== 'commit' || !live()) return 'changed';
    this.committing = true;
    const core = await this.ports.core(id, 'commit');
    if (core.result !== 'ok') return core.result;
    try {
      await this.ports.finish();
    } catch {
      return 'core';
    }
    return 'ok';
  }
}
