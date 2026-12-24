import { useEffect, useState } from 'react';
import { api } from './bridge';

const bytes = (key: string) => Uint8Array.from(atob(key.replace(/-/g, '+').replace(/_/g, '/')), (c) => c.charCodeAt(0));

/** The browser may wait for its carrier without an end. */
const soon = <T,>(work: Promise<T>) =>
  Promise.race([
    work,
    new Promise<never>((_, fail) => setTimeout(() => fail(new Error('This browser does not reach its notification service. Try again later.')), 20_000)),
  ]);

/** Whether this phone is told when an agent waits or is done. */
export function Alerts({ run }: { run: (work: () => Promise<unknown>) => Promise<boolean> }) {
  const [on, setOn] = useState<boolean | null>(null);
  const [busy, setBusy] = useState(false);
  const can = 'serviceWorker' in navigator && 'PushManager' in window;
  useEffect(() => {
    if (can) void run(async () => setOn((await api.push()).on && Notification.permission === 'granted'));
  }, [can, run]);
  if (!can) {
    return /iPhone|iPad/.test(navigator.userAgent) ? (
      <p className="quiet small">For notifications: Share, Add to Home Screen. Then open Slave from there, and pair it once more.</p>
    ) : null;
  }
  if (on === null) return null;

  const turn = async () => {
    setBusy(true);
    await run(async () => {
      const worker = await navigator.serviceWorker.register('/phone-sw.js');
      const old = await worker.pushManager.getSubscription();
      if (on) {
        await api.pushOff();
        await old?.unsubscribe();
        return setOn(false);
      }
      if ((await Notification.requestPermission()) !== 'granted') {
        throw new Error('Notifications are not allowed for Slave. Change it in the settings of this phone.');
      }
      await navigator.serviceWorker.ready;
      // one made for another Mac does not work with this one
      await old?.unsubscribe();
      const { key } = await api.push();
      const address = await soon(worker.pushManager.subscribe({ userVisibleOnly: true, applicationServerKey: bytes(key) }));
      await api.pushOn(address.toJSON());
      setOn(true);
    });
    setBusy(false);
  };
  return (
    <button className="row alerts" disabled={busy} aria-pressed={on} onClick={() => void turn()}>
      <span>{busy ? 'One moment…' : on ? 'Notifications are on' : 'Turn on notifications'}</span>
      <small>{on ? 'While you are away from the Mac. Press to turn off' : 'When an agent waits for you or is done'}</small>
    </button>
  );
}
