# Reporting a security concern

Conflux is a preview for private teams. Keep daemon profiles, recovery material, device credentials, account data and private project inputs off public issue trackers. Run development and validation only in the supported isolated guests. Read the [security model](docs/security.md) before enrolling a machine or a hosted provider.

[Report a vulnerability privately on GitHub](https://github.com/ConfluxLabs/conflux/security/advisories/new). Sign in and include the affected version, host architecture and a minimal reproduction with synthetic data. If the form is unavailable, contact the repository maintainers privately before sending details. Avoid sending active keys, live invitations, raw logs, private patches or unredacted screenshots. Revoke a credential at the issuing service if you suspect it was exposed.

## Before sharing source

- Check the exact Git tree and its reachable history. Use a [GitHub no-reply address](https://docs.github.com/en/account-and-profile/reference/email-addresses-reference) if you prefer to keep your personal address private. Check both the author and committer.
- Keep checkout previews, local model folders, private tool images, dependency registries, exported work, backups and screenshots outside the repository. The built-in templates have no real project commits.
- With Gitleaks installed, run `python3 -B scripts/verify_public_source.py .` on a full clone. The stricter preflight checks for non-public author addresses, local files, project pins, unexpected binary content and recognized credential patterns. It expects GitHub no-reply addresses. For a local review, add `--private-terms "$PATH_OUTSIDE_THE_REPO"` with one private identifier per line. Keep that file private. Inspect the diffs and artwork separately. Automated checks can miss sensitive data.
- Repository secret scanning and push protection cover recognized credential patterns. If GitHub blocks a push, remove any sensitive data from every affected commit and rotate any exposed credential. Recheck the outgoing history before trying again.
- If sensitive data entered Git, [review GitHub’s removal guidance](https://docs.github.com/en/authentication/keeping-your-account-and-data-secure/removing-sensitive-data-from-a-repository) before changing visibility. A force-push alone can leave old commits accessible.
- Review release files independently. Source checks cannot clear a binary, a third-party license or a project-specific worker image for redistribution. A task approval never authorizes a release or a change to the running application.
