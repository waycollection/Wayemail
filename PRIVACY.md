# Wayemail privacy policy

*Last updated: 22 December 2026*

Wayemail is a mail app that runs on your own computer. This policy says what it does with your
data. In short: **your mail stays between your computer and Google. Nobody else gets it, us
included.**

## What Wayemail accesses

When you add a Google account, you sign in to Google in your own web browser and allow Wayemail
to read, send and organize your Gmail (the `https://mail.google.com/` permission). Wayemail never
sees or stores your Google password.

With that permission, Wayemail:

- downloads your messages, labels and threads from Gmail, to show them to you;
- sends mail you write, and makes the changes you ask for (reading, archiving, labeling,
  deleting, moving messages);
- reads your account's email address and name, to show which account is which.

## Where your data goes

- **Your mail is stored only on your computer**, in Wayemail's folder in your home directory, so
  you can read and search it offline. Uninstalling Wayemail and deleting that folder removes it.
- **The sign-in token** Google gives Wayemail is kept in your system's keyring (Secret Service),
  not in a plain file.
- **Your data is sent only to Google**, over encrypted connections (TLS), to sync and send your
  mail. Wayemail has no servers. Nothing is sent to its developers or to anyone else: no
  analytics, no tracking, no advertising.
- **Sorting and summaries run on your computer.** Summaries are off until you turn them on. Then a
  small AI model is downloaded once from huggingface.co, which sees that download as any website
  does, and runs locally. Your mail is never sent to an AI service.
- **Pictures in emails** from other websites aren't loaded unless you choose to load them, so
  senders can't tell when you opened their mail.

## Google API data

Wayemail's use and transfer of information received from Google APIs adheres to the
[Google API Services User Data Policy](https://developers.google.com/terms/api-services-user-data-policy),
including the Limited Use requirements. Data from Google is used only to provide Wayemail's
mail features to you, is never sold, never used for advertising, and never read by people.

## Removing access

Logging out of an account in Wayemail deletes its sign-in token and its mail from your computer.
It changes nothing at Google and in no other app. To also take back the permission you gave, remove
Wayemail at [myaccount.google.com/permissions](https://myaccount.google.com/permissions).

## Contact

Questions about this policy: open an issue at
[github.com/waycollection/Wayemail](https://github.com/waycollection/Wayemail/issues).
