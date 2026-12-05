import { useEffect, useState, type FormEvent } from 'react';
import { AlertIcon, CheckIcon, EyeIcon, EyeOffIcon, HardDriveIcon } from './Icons';
import { isDesktopRuntime } from '../lib/platform';

interface AuthScreenProps {
  needsSetup: boolean;
  serverUrl: string;
  verifiedServerUrl: string | null;
  loading: boolean;
  error: string | null;
  onClearError: () => void;
  onServerUrlChange: (nextUrl: string) => void;
  onCheckServer: (url: string) => Promise<void>;
  onSubmit: (username: string, password: string) => Promise<void>;
  onTokenSubmit: (deviceToken: string) => Promise<void>;
}

export function AuthScreen({
  needsSetup,
  serverUrl,
  verifiedServerUrl,
  loading,
  error,
  onClearError,
  onServerUrlChange,
  onCheckServer,
  onSubmit,
  onTokenSubmit,
}: AuthScreenProps) {
  const desktop = isDesktopRuntime();
  const [authMode, setAuthMode] = useState<'password' | 'token'>('password');
  const [username, setUsername] = useState('');
  const [password, setPassword] = useState('');
  const [deviceToken, setDeviceToken] = useState('');
  const [showPassword, setShowPassword] = useState(false);
  const [showToken, setShowToken] = useState(false);
  const [showServerInput, setShowServerInput] = useState(desktop);
  const [submitting, setSubmitting] = useState(false);
  const [checkingServer, setCheckingServer] = useState(false);

  useEffect(() => {
    if (error && !desktop && serverUrl.trim() !== '') {
      setShowServerInput(true);
    }
  }, [error, desktop, serverUrl]);

  const handleCheckClick = async () => {
    if (checkingServer || submitting) {
      return;
    }
    setCheckingServer(true);
    try {
      await onCheckServer(serverUrl);
    } finally {
      setCheckingServer(false);
    }
  };

  const handleSubmit = async (e: FormEvent<HTMLFormElement>) => {
    e.preventDefault();
    if (submitting) {
      return;
    }
    setSubmitting(true);
    try {
      if (!needsSetup && authMode === 'token') {
        await onTokenSubmit(deviceToken.trim());
      } else {
        await onSubmit(username.trim(), password);
      }
    } finally {
      setSubmitting(false);
    }
  };

  return (
    <div className="flex min-h-screen items-center justify-center bg-slate-50 px-4 py-10">
      <div className="w-full max-w-md rounded-2xl border border-slate-200 bg-white p-7 shadow-sm">
        <div className="mb-6 flex items-center gap-3">
          <div className="flex h-10 w-10 items-center justify-center rounded-xl bg-blue-600 text-white shadow-sm">
            <HardDriveIcon className="h-5 w-5" />
          </div>
          <div>
            <h1 className="text-lg font-semibold text-slate-900">Eggman Sync</h1>
            <p className="text-xs text-slate-500">
              {needsSetup
                ? 'First-run setup — create your administrator account'
                : desktop
                  ? 'Enter your server address and sign in to start syncing'
                  : 'Self-hosted cloud storage & real-time folder sync'}
            </p>
          </div>
        </div>

        {!needsSetup && (
          <div className="mb-4 grid grid-cols-2 rounded-xl bg-slate-100 p-1 text-xs font-medium">
            <button
              type="button"
              onClick={() => {
                onClearError();
                setAuthMode('password');
              }}
              className={`rounded-lg py-1.5 transition ${
                authMode === 'password'
                  ? 'bg-white text-slate-900 shadow-xs'
                  : 'text-slate-600 hover:text-slate-900'
              }`}
            >
              Username & Password
            </button>
            <button
              type="button"
              onClick={() => {
                onClearError();
                setAuthMode('token');
              }}
              className={`rounded-lg py-1.5 transition ${
                authMode === 'token'
                  ? 'bg-white text-slate-900 shadow-xs'
                  : 'text-slate-600 hover:text-slate-900'
              }`}
            >
              Device Token
            </button>
          </div>
        )}

        {error && (
          <div
            role="alert"
            className="mb-4 flex items-start gap-2.5 rounded-xl border border-red-200 bg-red-50 px-3.5 py-3 text-sm text-red-800"
          >
            <AlertIcon className="mt-0.5 h-4 w-4 shrink-0 text-red-600" aria-hidden="true" />
            <div className="min-w-0 leading-snug">{error}</div>
          </div>
        )}

        {!error && verifiedServerUrl && (
          <div
            role="status"
            className="mb-4 flex items-start gap-2.5 rounded-xl border border-emerald-200 bg-emerald-50 px-3.5 py-2.5 text-xs text-emerald-800"
          >
            <CheckIcon className="mt-0.5 h-4 w-4 shrink-0 text-emerald-600" aria-hidden="true" />
            <div className="min-w-0 leading-snug">
              Connected to <span className="font-mono font-medium">{verifiedServerUrl}</span>
              {needsSetup ? ' — ready for first-run admin setup.' : ' — ready to sign in.'}
            </div>
          </div>
        )}

        <form onSubmit={handleSubmit} className="space-y-4">
          {showServerInput && (
            <div>
              <label htmlFor="eggman-server-url" className="mb-1.5 block text-xs font-medium text-slate-700">
                Server Address
              </label>
              <div className="flex gap-2">
                <input
                  id="eggman-server-url"
                  name="server_url"
                  type="text"
                  inputMode="url"
                  autoComplete="url"
                  value={serverUrl}
                  onChange={(e) => {
                    onClearError();
                    onServerUrlChange(e.target.value);
                  }}
                  placeholder="http://127.0.0.1:8080"
                  required={desktop}
                  spellCheck={false}
                  autoCapitalize="none"
                  autoCorrect="off"
                  enterKeyHint="next"
                  className="w-full rounded-xl border border-slate-300 bg-white px-3 py-2 text-sm text-slate-900 outline-none transition focus:border-blue-500 focus:ring-2 focus:ring-blue-100"
                />
                <button
                  type="button"
                  onClick={() => void handleCheckClick()}
                  disabled={checkingServer || submitting || loading}
                  className="shrink-0 rounded-xl border border-slate-300 px-3 py-2 text-xs font-medium text-slate-700 transition hover:bg-slate-50 disabled:opacity-50"
                >
                  {checkingServer ? 'Checking...' : 'Test'}
                </button>
              </div>
              <p className="mt-1.5 text-[11px] text-slate-500">
                Example: <code className="rounded bg-slate-100 px-1">http://127.0.0.1:8080</code> or{' '}
                <code className="rounded bg-slate-100 px-1">https://sync.example.com</code>
              </p>
            </div>
          )}

          {!needsSetup && authMode === 'token' ? (
            <div>
              <label htmlFor="eggman-device-token" className="mb-1.5 block text-xs font-medium text-slate-700">
                Device Sync Token
              </label>
              <div className="relative">
                <input
                  id="eggman-device-token"
                  name="device_token"
                  type={showToken ? 'text' : 'password'}
                  value={deviceToken}
                  onChange={(e) => {
                    onClearError();
                    setDeviceToken(e.target.value);
                  }}
                  autoComplete="off"
                  spellCheck={false}
                  autoCapitalize="none"
                  autoCorrect="off"
                  minLength={10}
                  required
                  enterKeyHint="done"
                  placeholder="egm_..."
                  className="w-full rounded-xl border border-slate-300 bg-white py-2 pl-3 pr-10 font-mono text-sm text-slate-900 outline-none transition focus:border-blue-500 focus:ring-2 focus:ring-blue-100"
                />
                <button
                  type="button"
                  onClick={() => setShowToken((prev) => !prev)}
                  aria-pressed={showToken}
                  aria-label={showToken ? 'Hide token' : 'Show token'}
                  className="absolute inset-y-0 right-2 flex items-center px-1.5 text-slate-400 hover:text-slate-700"
                >
                  {showToken ? <EyeOffIcon className="h-4 w-4" /> : <EyeIcon className="h-4 w-4" />}
                </button>
              </div>
              <p className="mt-1.5 text-[11px] text-slate-500">
                Paste a revocable <code className="rounded bg-slate-100 px-1">egm_...</code> token created in Settings → Device Sync Tokens.
              </p>
            </div>
          ) : (
            <>
              <div>
                <label htmlFor="eggman-username" className="mb-1.5 block text-xs font-medium text-slate-700">
                  Username
                </label>
                <input
                  id="eggman-username"
                  name="username"
                  type="text"
                  value={username}
                  onChange={(e) => {
                    onClearError();
                    setUsername(e.target.value);
                  }}
                  autoComplete="username"
                  spellCheck={false}
                  autoCapitalize="none"
                  autoCorrect="off"
                  minLength={3}
                  maxLength={64}
                  required
                  enterKeyHint="next"
                  placeholder="studio-admin"
                  className="w-full rounded-xl border border-slate-300 bg-white px-3 py-2 text-sm text-slate-900 outline-none transition focus:border-blue-500 focus:ring-2 focus:ring-blue-100"
                />
              </div>

              <div>
                <label htmlFor="eggman-password" className="mb-1.5 block text-xs font-medium text-slate-700">
                  Password
                </label>
                <div className="relative">
                  <input
                    id="eggman-password"
                    name="password"
                    type={showPassword ? 'text' : 'password'}
                    value={password}
                    onChange={(e) => {
                      onClearError();
                      setPassword(e.target.value);
                    }}
                    autoComplete={needsSetup ? 'new-password' : 'current-password'}
                    minLength={8}
                    maxLength={128}
                    required
                    enterKeyHint="done"
                    placeholder="At least 8 characters"
                    className="w-full rounded-xl border border-slate-300 bg-white py-2 pl-3 pr-10 text-sm text-slate-900 outline-none transition focus:border-blue-500 focus:ring-2 focus:ring-blue-100"
                  />
                  <button
                    type="button"
                    onClick={() => setShowPassword((prev) => !prev)}
                    aria-pressed={showPassword}
                    aria-label={showPassword ? 'Hide password' : 'Show password'}
                    className="absolute inset-y-0 right-2 flex items-center px-1.5 text-slate-400 hover:text-slate-700"
                  >
                    {showPassword ? <EyeOffIcon className="h-4 w-4" /> : <EyeIcon className="h-4 w-4" />}
                  </button>
                </div>
              </div>
            </>
          )}

          <button
            type="submit"
            disabled={submitting || loading}
            className="w-full rounded-xl bg-blue-600 px-4 py-2.5 text-sm font-medium text-white shadow-sm transition hover:bg-blue-700 disabled:cursor-not-allowed disabled:opacity-60"
          >
            {submitting
              ? 'Connecting...'
              : needsSetup
                ? 'Create Admin Account'
                : authMode === 'token'
                  ? 'Connect with Token'
                  : 'Connect & Sign In'}
          </button>
        </form>

        {!desktop && (
          <div className="mt-4 text-center">
            <button
              type="button"
              onClick={() => setShowServerInput((prev) => !prev)}
              className="text-xs text-slate-500 underline-offset-2 hover:text-slate-800 hover:underline"
            >
              {showServerInput ? 'Use current web origin' : 'Connect to a different server address'}
            </button>
          </div>
        )}
      </div>
    </div>
  );
}
