import { useEffect, useState } from 'react';
import { api } from '../core/bridge';
import type { PhoneState } from '../core/types';
import { Drop } from '../ui/Drop';
import { type Run, quietly } from '../ui/useDraft';

type Pairing = Awaited<ReturnType<typeof api.pairPhone>>;

/** The user's phone: turning it on, pairing, and what was done from it. */
export function PhonePage({ run, beat }: { run: Run; beat: number }) {
  const [state, setState] = useState<PhoneState | null>(null);
  const [pairing, setPairing] = useState<Pairing | null>(null);
  const [known, setKnown] = useState(0);
  const look = () => run(async () => setState(await api.phone()));
  useEffect(() => {
    void quietly(run, async () => setState(await api.phone()));
  }, [beat, run]);
  useEffect(() => {
    if (!pairing) return;
    const wait = setTimeout(() => setPairing(null), pairing.seconds * 1000);
    return () => clearTimeout(wait);
  }, [pairing]);
  if (!state) return null;

  const { on, awake, port, tailscale, phones, error } = state;
  // the code was used
  if (pairing && phones.length > known) setPairing(null);
  const set = (nextOn: boolean, nextAwake: boolean) =>
    run(async () => {
      try {
        setState(await api.setPhone(nextOn, nextAwake));
      } finally {
        void look();
      }
    });
  const ready = tailscale.running && tailscale.serving;

  return (
    <div className="page">
      <header>
        <h1>Phone</h1>
        <p>
          See what your agents do, allow or refuse what waits, write and stop, from your phone. Only paired phones
          get in. Settings, rules and closed folders can only be changed here. Activity shows what was done from it.
        </p>
      </header>
      <section className="card">
        <label className="tick">
          <input type="checkbox" checked={on} onChange={(e) => set(e.target.checked, awake)} />
          Let paired phones in
        </label>
        <label className="tick">
          <input type="checkbox" checked={awake} disabled={!on} onChange={(e) => set(on, e.target.checked)} />
          Keep this Mac awake for it, while it is plugged in and open
        </label>
        {error && <p className="wrong">{error}</p>}
      </section>
      {on && (
        <section className="card">
          <h2>
            The way to your phone
            <span className="tabs">
              <button onClick={look}>Look again</button>
            </span>
          </h2>
          {ready ? (
            <p>
              Ready at <code>{tailscale.url}</code>, for the devices in your Tailscale network only.
            </p>
          ) : (
            <ol className="phone-steps">
              {!tailscale.installed && <li>Install Tailscale on this Mac (tailscale.com/download).</li>}
              {!tailscale.running && <li>Open Tailscale on this Mac and sign in.</li>}
              <li>Install it on your phone, and sign in with the same account.</li>
              <li>
                Run this once in a terminal: <code>tailscale serve --bg http://127.0.0.1:{port}</code>
              </li>
            </ol>
          )}
        </section>
      )}
      {on && (
        <section className="card">
          <h2>
            Paired phones
            <span className="tabs">
              <button
                className="primary"
                onClick={() =>
                  run(async () => {
                    setKnown(phones.length);
                    setPairing(await api.pairPhone());
                  })
                }
              >
                Pair a phone
              </button>
            </span>
          </h2>
          {pairing && (
            <div className="pairing">
              {pairing.picture && (
                <img alt="Code for the phone's camera" src={`data:image/svg+xml,${encodeURIComponent(pairing.picture)}`} />
              )}
              <div>
                <strong>
                  {pairing.code.slice(0, 4)}-{pairing.code.slice(4)}
                </strong>
                <p>
                  {pairing.picture ? 'Point the camera at the picture, or type the code' : 'Type the code'} on your
                  phone. It works once, for {pairing.seconds / 60} minutes.
                </p>
              </div>
            </div>
          )}
          <p>
            For notifications on an iPhone, open the address in Safari, choose Share, then Add to Home Screen, and pair
            it there. They come while nobody uses this Mac, and are encrypted: Apple carries them and cannot read them.
          </p>
          {phones.length === 0 && !pairing && <p>None.</p>}
          {phones.map((phone) => (
            <div key={phone.id} className="line">
              <span>
                <b>{phone.name}</b> <small>last seen {new Date(phone.seen).toLocaleString()}</small>
              </span>
              <Drop
                what={phone.name}
                onDrop={() =>
                  run(async () => {
                    await api.forgetPhone(phone.id);
                    await look();
                  })
                }
              />
            </div>
          ))}
        </section>
      )}
    </div>
  );
}
