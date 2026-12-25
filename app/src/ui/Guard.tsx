import { Component, type ReactNode } from 'react';

interface Props {
  /** Shown in its place when it cannot be drawn. */
  instead: ReactNode;
  children: ReactNode;
}

/** One thing that cannot be drawn does not take the rest of the window with it. */
export class Guard extends Component<Props, { failed: boolean }> {
  state = { failed: false };

  static getDerivedStateFromError() {
    return { failed: true };
  }

  componentDidCatch(error: unknown) {
    console.error('This could not be drawn', error);
  }

  render() {
    return this.state.failed ? this.props.instead : this.props.children;
  }
}

export const Broken = () => (
  <div className="empty" role="alert">
    <h1>This page could not be shown</h1>
    <p>Nothing is lost, and what your agents do goes on.</p>
    <button className="primary" onClick={() => location.reload()}>
      Load it again
    </button>
  </div>
);
