import { Component, type ErrorInfo, type ReactNode } from 'react';
import './page-failure.css';

interface Props {
  children: ReactNode;
  /** Loads the window's page again. */
  reload?: () => void;
}
interface State {
  details: string | undefined;
  copied: boolean;
}

/**
 * Stands in for the whole interface when drawing it throws: what happened, what is not affected,
 * and a way to load it again. Scripts that never ran are public/startup-guard.js's to explain.
 */
export class PageFailure extends Component<Props, State> {
  override state: State = { details: undefined, copied: false };

  static getDerivedStateFromError(error: unknown): Partial<State> {
    return {
      details: error instanceof Error ? (error.stack ?? error.message) : String(error),
      copied: false,
    };
  }

  override componentDidCatch(_error: unknown, info: ErrorInfo) {
    // The startup screen would otherwise cover this for good.
    document.getElementById('aura-splash')?.remove();
    this.setState(({ details }) => ({ details: `${details ?? ''}${info.componentStack ?? ''}` }));
  }

  #copy = async () => {
    const copied = await window.aura.v1
      .writeClipboard({ text: (this.state.details ?? '').slice(0, 20_000) })
      .catch(() => undefined);
    this.setState({ copied: copied?.ok === true });
  };

  override render() {
    const { children, reload = () => window.location.reload() } = this.props;
    if (this.state.details === undefined) return children;
    return (
      <main className="page-failure">
        <div role="alert">
          <h1>界面出错了</h1>
          <p>Aura Core 和正在运行的任务不受影响。重新载入后仍然如此，请重启 Aura。</p>
        </div>
        <footer>
          <button className="button" onClick={() => void this.#copy()} type="button">
            {this.state.copied ? '已复制' : '复制错误详情'}
          </button>
          <button autoFocus className="button is-primary" onClick={reload} type="button">
            重新载入
          </button>
        </footer>
      </main>
    );
  }
}
