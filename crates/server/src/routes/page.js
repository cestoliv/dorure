// The secret of the link and the session stay in variables. They never go into the page, the
// storage or a URL.

const name = location.pathname.split('/').pop();
const section = document.getElementById(name);
const token = location.hash.slice(1);
history.replaceState(null, '', location.pathname + location.search);
// Another link to the same page, opened in this tab, changes only the fragment.
addEventListener('hashchange', () => location.reload());

const status = document.getElementById('status');

function say(text, isError = false) {
  status.textContent = text;
  status.classList.toggle('error', isError);
}

async function post(path, body, session) {
  const headers = { 'Content-Type': 'application/json' };
  if (session) headers.Authorization = `Bearer ${session}`;
  let response;
  try {
    // The path is relative, so that the server also works below a path of its host.
    response = await fetch(`v1/${path}`, { method: 'POST', headers, body: JSON.stringify(body) });
  } catch {
    throw new Error('The server does not answer. Try again.');
  }
  const answer = await response.json().catch(() => null);
  if (!response.ok) {
    const text = answer?.message ?? 'Something went wrong. Try again.';
    throw new Error(text[0].toUpperCase() + text.slice(1));
  }
  return answer;
}

// Signs in for one piece of work, and signs out also when the work fails.
async function withSession({ email, password }, work) {
  const { secret } = await post('auth/sign-in', { email, password, device_name: 'Web page' });
  const signOut = () => post('auth/sign-out', undefined, secret).then(
    () => '',
    () => '\nThis page could not sign out. Revoke the session "Web page" in your list of tokens.',
  );
  let text;
  try {
    text = await work(secret);
  } catch (error) {
    error.message += await signOut();
    throw error;
  }
  return text + await signOut();
}

// Each action takes the fields of its form and returns the text to show.
const actions = {
  'answer-device': (fields, button) => withSession(fields, async (session) => {
    const approve = button?.value === 'approve';
    await post('oauth/device/approve', { user_code: fields.user_code, approve }, session);
    return approve
      ? 'The device is connected. Go back to your terminal.'
      : 'The device is denied.';
  }),
  'sign-up': async ({ display_name, password }) => {
    const user = await post('auth/sign-up', {
      token, display_name, password, time_zone: Intl.DateTimeFormat().resolvedOptions().timeZone,
    });
    return user.email_verified
      ? 'Your account is ready. Sign in from an app or the command line.'
      : 'Your account is ready. Open the link in the mail that we sent you, then sign in.';
  },
  join: (fields) => withSession(fields, async (session) => {
    const workspace = await post('auth/accept-invitation', { token }, session);
    // The status line keeps line breaks, and a name must not add lines of its own.
    return `You joined ${workspace.name.replace(/\s+/g, ' ')}.`;
  }),
  verify: async () => {
    await post('auth/verify-email', { token });
    return 'Your address is verified. You can sign in.';
  },
  reset: async ({ password }) => {
    await post('auth/reset-password', { token, password });
    return 'Your password is changed. Sign in with the new one.';
  },
};

for (const form of section.querySelectorAll('form')) {
  form.addEventListener('submit', async (event) => {
    event.preventDefault();
    const fields = Object.fromEntries(new FormData(form));
    const buttons = section.querySelectorAll('button');
    for (const button of buttons) button.disabled = true;
    say('One moment.');
    try {
      say(await actions[form.id](fields, event.submitter));
      form.reset();
      section.hidden = true;
    } catch (error) {
      say(error.message, true);
    } finally {
      for (const button of buttons) button.disabled = false;
    }
  });
}

if (name === 'device') {
  const code = new URLSearchParams(location.search).get('user_code');
  // The person has to see the code that they approve, so other text does not go into the field.
  if (/^[A-Z]{4}-[A-Z]{4}$/.test(code)) section.querySelector('[name=user_code]').value = code;
}
if (name === 'device' || token) {
  section.hidden = false;
} else {
  say('This link is not complete. Open it again from where you got it.', true);
}
