# Threat model

## Protected

The account credential, the user's media on the server and on disk, and the
privacy of file names and metadata.

## Threats and answers

| Threat | Answer |
| --- | --- |
| Credential theft from disk | Only in the operating system's store; never in files or logs |
| Session in the sign-in window read by another program | Random port on this computer only, open only during the sign-in; the profile is deleted. A program of the same user can still reach it |
| Token sent to another host | Fixed hosts, no redirects, verified TLS also through a proxy |
| Hostile or changed server answers | Strict decoding, size limits, checked download hosts |
| File names that escape the folder | Names are sanitized; reserved Windows names are changed |
| Deleting the wrong item | One gate, account compared twice, dedup key checked, unknown blocks |
| Repeating a delete after a crash | State on disk before the request; the server is asked first |
| Losing the only good copy | Two checks, byte comparison and a review by default; fewer checks and deletion only in the modes the user picks |
| Another local program calling the first instance | The local port reads nothing; the only effect is showing the window |
| A false or damaged update | Only this repository's releases over verified TLS, redirects only within GitHub, size and SHA-256 as GitHub states them, a trial start, and the old version kept until the new one is in place |
| Damaged database | Checked when opened and refused |

## Not covered

- Malware or another person with access to the user's session on this computer.
- Google suspending an account for using an unofficial client.
- Server behavior changing after a check.
- Someone who takes over this repository on GitHub: updates are not signed with
  a key of their own.

There is no telemetry. The program contacts Google, and GitHub to look
for new versions, which the user can turn off.
