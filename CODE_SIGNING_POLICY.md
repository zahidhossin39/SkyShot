# Code signing policy

Free code signing provided by [SignPath.io](https://signpath.io), certificate by [SignPath Foundation](https://signpath.org).

Windows builds of Sky Shot are built from this repository's source by GitHub Actions ([release workflow](.github/workflows/release.yml)) and signed only after a maintainer approves each release. Nothing built outside that workflow is signed.

## Team roles

- **Committers and reviewers:** [zahidhossin39](https://github.com/zahidhossin39) (owner), [MJ-Polok](https://github.com/MJ-Polok), [8Masum](https://github.com/8Masum). Every pull request from anyone else is reviewed by a committer before it is merged.
- **Approvers:** [zahidhossin39](https://github.com/zahidhossin39). Every signing request is approved by hand.

All team members use multi-factor authentication on GitHub and SignPath.

## Privacy policy

This program will not transfer any information to other networked systems unless specifically requested by the user or the person installing or operating it.

The only network traffic Sky Shot makes:

- **Update check:** a few seconds after start, and when you press *Check for updates*, it downloads `latest.json` from this repository's GitHub releases. No screenshots, settings or personal data are sent. GitHub's [privacy statement](https://docs.github.com/site-policy/privacy-policies/github-general-privacy-statement) applies.
- **AI re-read (off by default):** only if you enter your own API key and press the button, the selected image is sent to the provider you chose (Google Gemini or Anthropic Claude), under that provider's privacy policy.

Text recognition (OCR), blur, annotations and History all run on your device. See [SECURITY.md](SECURITY.md) for more.
