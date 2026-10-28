// 页面级错误边界：单个页面出错不影响整个应用
import { Component, type ReactNode } from 'react';
import { Button, Card, Empty } from './ui';
import { TriangleAlert } from 'lucide-react';

export class ErrorBoundary extends Component<{ children: ReactNode; resetKey: string }, { error: Error | null }> {
  state = { error: null as Error | null };

  static getDerivedStateFromError(error: Error) {
    return { error };
  }

  componentDidUpdate(prev: { resetKey: string }) {
    if (prev.resetKey !== this.props.resetKey && this.state.error) this.setState({ error: null });
  }

  render() {
    if (!this.state.error) return this.props.children;
    return (
      <Card>
        <Empty
          icon={<TriangleAlert className="size-5" />}
          title="页面出错了"
          desc={this.state.error.message}
          action={<Button size="sm" onClick={() => this.setState({ error: null })}>重试</Button>}
        />
      </Card>
    );
  }
}
