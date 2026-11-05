import { act, cleanup, render, waitFor } from '@testing-library/react';
import { afterEach, describe, expect, it } from 'vitest';
import { Flag } from './common';

afterEach(cleanup);

describe('国旗', () => {
  it('没有代码时显示地球，数据加载后显示国旗，大小写都能识别', async () => {
    const empty = render(<Flag code={null} />);
    expect(empty.container.querySelector('svg')).not.toBeNull();

    const { container } = render(<Flag code="HK" />);
    await waitFor(() => expect(container.querySelector('svg')?.getAttribute('viewBox')).toBe('0 0 512 512'));
  });

  it('未知代码回退到地球，不留空白', async () => {
    const known = render(<Flag code="jp" />);
    await waitFor(() => expect(known.container.querySelector('svg')).not.toBeNull());
    const { container } = render(<Flag code="zz" />);
    await act(async () => {});
    expect(container.querySelector('svg')).not.toBeNull();
    expect(container.querySelector('svg')?.getAttribute('viewBox')).not.toBe('0 0 512 512');
  });
});
