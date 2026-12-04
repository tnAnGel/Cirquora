import * as P from '@radix-ui/react-popover';
import type { ReactNode } from 'react';
import { cn } from './cn';

/** Small anchored panel for grouped controls (e.g. collapsed toolbar filters). */
export function Popover({
  trigger,
  children,
  align = 'start',
  className,
}: {
  trigger: ReactNode;
  children: ReactNode;
  align?: 'start' | 'center' | 'end';
  className?: string;
}) {
  return (
    <P.Root>
      <P.Trigger asChild>{trigger}</P.Trigger>
      <P.Portal>
        <P.Content
          align={align}
          sideOffset={4}
          collisionPadding={8}
          className={cn('cq-pop z-50 w-[260px] max-w-[calc(100vw-16px)] rounded-lg bg-surface-2 p-3 text-base text-fg shadow-pop outline-none', className)}
        >
          {children}
        </P.Content>
      </P.Portal>
    </P.Root>
  );
}
