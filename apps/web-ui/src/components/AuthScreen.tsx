import { useState, type FormEvent } from 'react';
import { EyeIcon, EyeOffIcon, HardDriveIcon } from './Icons';
import { isDesktopRuntime } from '../lib/platform';

interface AuthScreenProps {
  needsSetup: boolean;
  serverUrl: string;
  loading: boolean;
  error: string | null;
  onServerUrlChange: (nextUrl: string) => void;
  onRefreshStatus: (url: string) => void;
  onSubmit: (username: string, password: string) => Promise<void>;
  onTokenSubmit: (deviceToken: string) => Promise<void>;
}

export function AuthScreen({
  needsSetup,
  serverUrl,
  loading,
  error,
  onServerUrlChange,
  onRefreshStatus,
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
                : 'Self-hosted cloud storage & real-time folder sync'}
            </p>
          </div>
        </div>

        {!needsSetup && (
          <div className="mb-4 grid grid-cols-2 rounded-xl bg-slate-100 p-1 text-xs font-medium">
            <button
              type="button"
              onClick={() => setAuthMode('password')}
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
              onClick={() => setAuthMode('token')}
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
            className="mb-4 rounded-xl border border-red-200 bg-red-50 px-3.5 py-2.5 text-sm text-red-700"
          >
            {error}
          </div>
        )}

        <form onSubmit={handleSubmit} className="space-y-4">
          {showServerInput && (
            <div>
              <label htmlFor="eggman-server-url" className="mb-1.5 block text-xs font-medium text-slate-700">
                Server URL
              </label>
              <div className="flex gap-2">
                <input
                  id="eggman-server-url"
                  name="server_url"
                  type="url"
                  value={serverUrl}
                  onChange={(e) => onServerUrlChange(e.target.value)}
                  placeholder="http://127.0.0.1:8080"
                  spellCheck={false}
                  autoCapitalize="none"
                  className="w-full rounded-xl border border-slate-300 bg-white px-3 py-2 text-sm text-slate-900 outline-none transition focus:border-blue-500 focus:ring-2 focus:ring-blue-100"
                />
                <button
                  type="button"
                  onClick={() => onRefreshStatus(serverUrl)}
                  disabled={loading}
                  className="shrink-0 rounded-xl border border-slate-300 px-3 py-2 text-xs font-medium text-slate-700 transition hover:bg-slate-50 disabled:opacity-50"
                >
                  Connect
                </button>
              </div>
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
                  onChange={(e) => setDeviceToken(e.target.value)}
                  autoComplete="off"
                  spellCheck={false}
                  autoCapitalize="none"
                  minLength={10}
                  required
                  enterKeyHint="done"
                  placeholder="egm_..."
                  className="w-full rounded-xl border border-slate-300 bg-white py-2 pl-3 pr-10 font-mono text-sm text-slate-900 outline-none transition focus:border-blue-500 focus:ring-2 focus:ring-blue-100"
                />
                <button
                  type="button"
                  onClick={() => setShowToken((prev) => !prev)}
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
                  onChange={(e) => setUsername(e.target.value)}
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
                    onChange={(e) => setPassword(e.target.value)}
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
              ? 'Please wait...'
              : needsSetup
                ? 'Create Admin Account'
                : authMode === 'token'
                  ? 'Connect with Token'
                  : 'Sign In'}
          </button>
        </form>

        {!desktop && (
          <div className="mt-4 text-center">
            <button
              type="button"
              onClick={() => setShowServerInput((prev) => !prev)}
              className="text-xs text-slate-500 underline-offset-2 hover:text-slate-800 hover:underline"
            >
              {showServerInput ? 'Hide custom server URL' : 'Connect to a different server URL'}
            </button>
          </div>
        )}
      </div>
    </div>
  );
}
