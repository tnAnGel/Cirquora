import { describe, expect, it } from 'vitest';
import { render, screen } from '@testing-library/react';
import i18n from '@/i18n';
import { CountryBadge, flagUrl } from '@/components/ui';

describe('CountryBadge', () => {
  it('renders a flag image for a valid code, with country name as accessible name and code in tooltip', async () => {
    await i18n.changeLanguage('en');
    const { container } = render(<CountryBadge code="se" />);
    const el = screen.getByRole('img', { name: 'Sweden' });
    expect(el).toHaveAttribute('title', 'SE · Sweden');
    expect(container.querySelector('img')).toHaveAttribute('src', expect.stringContaining('se'));
    expect(flagUrl('SE')).toBe(flagUrl('se'));
  });
  it('falls back to a globe placeholder for unknown or invalid codes', () => {
    for (const c of ['ZZZ', 'X', '1!', '']) {
      const { container, unmount } = render(<CountryBadge code={c} />);
      expect(container.querySelector('img')).toBeNull();
      expect(container.querySelector('svg')).not.toBeNull();
      unmount();
    }
    expect(flagUrl('QQ')).toBeNull();
  });
});
