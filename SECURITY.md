# Security

## Report a problem privately

Use GitHub's private reporting: on the repository page, open **Security**, then **Report a
vulnerability**, or go to
<https://github.com/KiloHertzian/Open-Headstage/security/advisories/new>.

If there is no **Report a vulnerability** button, private reporting is not switched on. Then open
a public issue that says only that you have a security problem to report, with no details, and wait
for the maintainer to arrange a private channel.

Please do not put the details of a security problem in a public issue.

Say what you did, what happened, which program and which commit, and attach a file that shows the
problem if there is one.

## What is covered

The code on the `main` branch. There are no downloadable builds yet.

The places where outside data enters the programs are the likeliest to matter: SOFA ear files, room
WAV and JSON files, headphone and target CSV files, the headphone corrections and measurements that
the Linux and Android apps download from `raw.githubusercontent.com`, audio files played by the Android app, and
the Linux app's commands on standard input.

The Linux and Android apps download only after a click or tap: when the correction you choose is not on
your device or its file is damaged, or when you press "Download again". The plug-in never connects to
the internet.

This is a volunteer project: there is no promised response time.
