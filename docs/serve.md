# Serving results

`voxstrata serve <dir>` serves the result stores under a directory over HTTP. A viewer on the same
machine or on another one lists the stores, opens one, and draws each output time of a running
simulation soon after the writer has finished it. The server can also start a run of a study in the
directory and stop it. The viewer is a separate project, on its own site,
[matthiaskoenig.github.io/voxstrata-viewer](https://matthiaskoenig.github.io/voxstrata-viewer/).
The routes, messages and events are the contract `serve-1` ([Contracts](contracts.md#serve-1)).

## Start

```bash
voxstrata serve results/ --cors https://matthiaskoenig.github.io
# listening on 127.0.0.1:8787
```

`--cors` is what lets the viewer's site read the server: without it the browser gives the page no
answer, because the page and the server are of different origins ([CORS](#cors)). There is no
default origin.

The server lists every directory below `results/` that holds `result.zarr/zarr.json`, a `result/4`
(finite elements) or `result/5` (voxel engine) store, and the stores that appear later. It binds to
`127.0.0.1:8787`, which only the machine itself reaches; the first line it prints is the address it
listens on, which differs from `--bind` where the port was 0. It runs until Ctrl-C or SIGTERM.

| Option | Meaning |
|---|---|
| `--bind <addr>` | the address and port, default `127.0.0.1:8787`; any address but a loopback one needs `--token` |
| `--token <file>` | a file holding the token every request must carry ([The token](#the-token)) |
| `--max-runs <n>` | the most runs started through the server going at once, default 1; 0 turns run control off |
| `--cors <origin>...` | the origins of web pages allowed to read the server ([CORS](#cors)) |

The server never changes a store. It writes in `<dir>/.voxstrata-serve/`, its own records, which it
never lists as a store, and it makes the output directory of each run it starts.

## Watch from the viewer

Start the server with `--cors` for the viewer's site (above), then open the site with the server's
address as the store:

```text
https://matthiaskoenig.github.io/voxstrata-viewer/?store=http://127.0.0.1:8787/
```

The address of the server alone opens a list of its stores. The address of one store,
`http://127.0.0.1:8787/stores/<path>/result.zarr`, opens that store. While a run writes it, the
viewer receives an event for each output time the writer completes and shows it. Where the server
cannot be reached for events, or the address is that of a plain file server, the viewer polls the
store's `written` instead.

A page served over `https` (GitHub Pages) can read `http://127.0.0.1:8787` and
`http://localhost:8787`: Chrome and Firefox treat these as potentially trustworthy, Safari may block
them. Chrome may ask once whether the page may access devices on the local network. A page over
`https` cannot read `http://<lan-ip>:8787` or any other plain `http` address (mixed content). For a
server on another machine, put a TLS proxy in front of it ([TLS](#tls)).

## Runs

Where `--max-runs` is above 0, the server starts runs of a study file under `<dir>`. A request is a
study path and an output directory, both relative to `<dir>`, and the output directory must not
exist:

```bash
curl -X POST http://127.0.0.1:8787/api/runs \
  -H 'Content-Type: application/json' \
  -d '{"type": "run_request", "study": "studies/lobule.study.json", "out": "runs/lobule-1"}'
```

A request may also give `engine` (`"fem"` or `"voxel"`), `voxel_um` (the voxel edge in um, above 0,
with `"engine": "voxel"` only, which maps a study of the finite elements onto voxels) and `threads`
(at least 1). A lobule study on the voxel engine is `{"study": "...", "out": "...", "engine":
"voxel", "voxel_um": 10}`. The answer is 201 with the run's record. The server runs `voxstrata run
<study> --out <out>`, with `--engine`, `--voxel-um` and `--threads` where given, as a process of its
own, with the server's environment (so `VOXSTRATA_THREADS` and the other variables of [Running a
study](usage.md) apply) and no further options. The viewer follows the run through the `run` events
of `/api/events`, which carry the states `starting`, `running`, then `done`, `failed` or `stopped`,
and the last lines of its log. `DELETE /api/runs/<id>` stops the run: the server ends its process
group and the run is `stopped`. A request that goes outside `<dir>`, for a study or an output
directory, or with options that do not go together, is refused with 400; one beyond `--max-runs`
with 409.

A run's log and its record are kept in `<dir>/.voxstrata-serve/runs/<id>/` (`log.txt` and
`run.json`), also after it ended. Stopping the server does not stop its runs: they are processes of
their own and go on writing their stores. The record of a run left going reads as `failed` when the
next server starts on the directory, because nobody follows it any more; the run itself may still be
going or may have finished.

## The token

Any address but a loopback one needs a token. Put it in a file and give the file:

```bash
openssl rand -hex 24 > token.txt
chmod 600 token.txt
voxstrata serve results/ --bind 0.0.0.0:8787 --token token.txt
```

Every request must then carry `Authorization: Bearer <token>`, and is answered 401 without it. A
token never goes into a URL. The viewer takes it in the fragment of its own address (`#token=...`,
which a browser does not send) or in a field of its open dialog, and keeps it for the browser
session. A token on a plain `http` connection crosses the network in clear text, so give a server on
another machine TLS as well.

## CORS

A viewer on another site can read the server only where the server allows its origin:

```bash
voxstrata serve results/ --cors https://matthiaskoenig.github.io
```

`--cors` takes origins: a scheme, a lowercase host and a port where it is not the scheme's, with no
path and no trailing slash. Several are listed after the one flag. Without `--cors` a browser
refuses the reads of a page of another origin. The server answers the preflight of a page that asks
for the private network as well, and a refused token with the CORS headers, so that the viewer can
tell it from a network failure.

## TLS

The server speaks plain HTTP. For a server on another machine reached from an `https` page, run a
reverse proxy that holds the certificate. With [Caddy](https://caddyserver.com), a Caddyfile of five
lines:

```text
voxstrata.example.org {
    reverse_proxy 127.0.0.1:8787
}
```

Caddy gets a certificate for the name and proxies to the server, which stays on `127.0.0.1`. Anyone
who reaches the proxy reaches the server, so start the server with `--token` as well; the proxy
passes the `Authorization` header on. Caddy sends an event stream (`text/event-stream`) on as it
comes, so the proxy needs no option for it. Start the server with `--cors <origin of the viewer's
site>`, and open the viewer with `?store=https://voxstrata.example.org/`.
