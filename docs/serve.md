# Serving results

`voxstrata serve <dir>` serves the result stores and the geometry stores under a directory over
HTTP. Voxstrata Studio on the same machine or on another one lists the stores, opens one, and draws each
output time of a running simulation soon after the writer has finished it. The server can also start a run of a study in the
directory and stop it. Studio is a separate project
([matthiaskoenig/voxstrata-studio](https://github.com/matthiaskoenig/voxstrata-studio)), a native
application and a web application at
[matthiaskoenig.github.io/voxstrata-studio](https://matthiaskoenig.github.io/voxstrata-studio/).
The routes, messages and events are the contract `serve-1` ([Contracts](contracts.md#serve-1)).

## Start

```bash
voxstrata serve results/ --cors https://matthiaskoenig.github.io
# listening on 127.0.0.1:8787
# studio: https://matthiaskoenig.github.io/voxstrata-studio/?server=http://127.0.0.1:8787/#token=3f9c...
```

`--cors` is what lets Studio's web application read the server: without it the browser gives the
page no answer, because the page and the server are of different origins ([CORS](#cors)). There is
no default origin. The native application needs none.

The server lists every directory below `results/` that holds `result.zarr/zarr.json`, a `result/4`
(finite elements) or `result/5` (voxel engine) store, every `geometry/1` store below it, a
directory `geometry.zarr` or `<name>.geometry.zarr` as `voxstrata import` writes it, and the
stores that appear later. It binds to
`127.0.0.1:8787`, which only the machine itself reaches. The first line it prints is the address it
listens on, which differs from `--bind` where the port was 0; the second, after `studio: `, is Studio's link
that opens the server, with the token the server made at its start ([The token](#the-token)). It
runs until Ctrl-C or SIGTERM, and prints its warnings on stderr (`RUST_LOG=info` or `debug` for
more).

Every file of a geometry store is served `immutable` under the store's `href`, cached by the
browser for good, as a geometry store is never changed in place. That holds only for a store put
in place whole. `voxstrata import` writes the store into a hidden directory beside its target and
renames it to the target when it is complete, and `scripts/examples/cube_trees.sh` writes its
stores with `voxstrata import`. A store copied or unpacked into the served directory while the
server runs (`cp -r`, `rsync`, `tar x`) is listed as soon as its root `zarr.json` is there, and a
file Studio reads before the copy ends stays cached as it was then. Copy or unpack a store
outside the served directory, on the same file system, and `mv` it in.

| Option | Meaning |
|---|---|
| `--bind <addr>` | the address and port, default `127.0.0.1:8787` |
| `--token <file>` | a file holding the token every request must carry; without it the server makes one ([The token](#the-token)) |
| `--no-token` | no token, on a loopback address only |
| `--max-runs <n>` | the most runs started through the server going at once, default 1; 0 turns run control off |
| `--cors <origin>...` | the origins of web pages allowed to read the server ([CORS](#cors)) |

The server never changes a store. It writes in `<dir>/.voxstrata-serve/`, its own records, which it
never lists as a store, and it makes the output directory of each run it starts.

## Watch from Studio

Start the server with `--cors` for Studio's site (above), then open the address it printed
second, Studio's page with the server's address as `server` and the token in the fragment:

```text
https://matthiaskoenig.github.io/voxstrata-studio/?server=http://127.0.0.1:8787/#token=3f9c...
```

The native application opens the same link, in quotes: `voxstrata-studio '<link>'`
([Natively](https://github.com/matthiaskoenig/voxstrata-studio/blob/main/docs/url.md#natively)).
The address a server of 0.3.0-rc.1 and before prints is one of the retired viewer, which opens
nothing in Studio: open Studio with `?server=<the server's address>#token=<token>` instead.

The address of the server as `server` opens a list of its stores
([The view](https://github.com/matthiaskoenig/voxstrata-studio/blob/main/docs/url.md#the-view)).
The address of one store as `store` opens that store: the server's address and the store's `href`
as `GET /api/stores` lists it,
`http://127.0.0.1:8787/g/<generation>/stores/<path>/result.zarr` (a geometry store's ends in its
own directory, `<path>`), under which the files that never change again are cached for good
([Contracts](contracts.md#serve-1)). While a run writes it, Studio shows each output time soon
after the writer completes it: it reads the store's root again when an event of the server says
that the store grew, and every 3 s while output times are missing, which follows a store of a
plain file server too. Where the events of a server drop (a server which restarts, a proxy which
refuses or buffers them), Studio connects again after 1 s, 2 s, 4 s, 8 s and then every 10 s.
While a read of the store fails, the window says `The store could not be read again` over the
views, until one succeeds.

A store short of its output times is listed `running` unless its run said it ended: the server
lists the stores of runs it did not start too, as long as they write. One whose run of the server
was stopped or failed is `failed` ([Runs](#runs)); one whose writer died without a word stays
`running`.

The server watches the directories outside the stores and each store's `result.zarr`, one by one
(inotify on Linux), not the directories of the stores' chunks. Linux limits the watches of a user
(`fs.inotify.max_user_watches`, often 8192 or more): beyond them the server says so once on
stderr, and finds the changes there by listing the directory every 5 seconds instead.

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
  -H "Authorization: Bearer $TOKEN" \
  -H 'Content-Type: application/json' \
  -d '{"type": "run_request", "study": "studies/lobule.study.json", "out": "runs/lobule-1"}'
```

A request may also give `engine` (`"fem"` or `"voxel"`), `voxel_um` (the voxel edge in um, above 0,
with `"engine": "voxel"` only, which maps a study of the finite elements onto voxels) and `threads`
(at least 1). A lobule study on the voxel engine is `{"study": "...", "out": "...", "engine":
"voxel", "voxel_um": 10}`. The answer is 201 with the run's record. The server runs `voxstrata run
<study> --out <out>`, with `--engine`, `--voxel-um` and `--threads` where given, as a process of its
own, with the server's environment (so `VOXSTRATA_THREADS` and the other variables of [Running a
study](usage.md) apply) and no further options. Studio follows the run through the `run` events
of `/api/events`, which carry the states `starting`, `running`, then `done`, `failed` or `stopped`,
and the last lines of its log. `DELETE /api/runs/<id>` stops the run: the server ends its process
group and the run is `stopped`. A request that goes outside `<dir>`, for a study or an output
directory, into a store or below a directory holding one, with a key it does not know (a misspelt
option) or with options that do not go together, is refused with 400; one beyond `--max-runs` with
409; one whose body is not sent as `Content-Type: application/json` with 415.

A run that is stopped or fails leaves what it wrote: its store stays, listed as `failed` with the
output times it wrote, unless the run removed it (the voxel engine removes the store of a run that
fails by itself). A store made at the same path later, by another run, is listed as its own.

A run's log and its record are kept in `<dir>/.voxstrata-serve/runs/<id>/` (`log.txt` and
`run.json`), also after it ended. Stopping the server does not stop its runs: they are processes of
their own and go on writing their stores. The next server started on the directory takes over each
run still going: it stays `running`, the server follows it (polling once a second) and can stop
it, and when it ends it is `done` where its store has every output time, else `failed`, with no
exit code, which only the server that started it could know. A run whose process is gone by then
reads as `failed`.

## The token

Every request must carry `Authorization: Bearer <token>`, and is answered 401 without it. Without
`--token` the server makes a token at its start (32 random bytes as 64 hex digits, a new one at each
start) and prints Studio's link with it. For a token that stays, put it in a file and give
the file:

```bash
openssl rand -hex 24 > token.txt
chmod 600 token.txt
voxstrata serve results/ --bind 0.0.0.0:8787 --token token.txt
```

A token never goes into a URL the server reads. Studio takes it in the fragment of its link
(`#token=...`, which a browser does not send) or at the prompt of the server's list, keeps it for
the tab, and writes it into no address and no copied link; natively it comes from the link's
fragment or from `VOXSTRATA_TOKEN`
([The token](https://github.com/matthiaskoenig/voxstrata-studio/blob/main/docs/url.md#the-token)).
A token on a plain `http` connection crosses the network in clear text, so
give a server on another machine TLS as well.

`--no-token` serves without a token, on a loopback address only: then any program and any user of
the machine can read the stores and start runs. Pages of other sites are kept out with or without a
token. On a loopback address the server answers only requests to `127.0.0.1`, `localhost`, `[::1]`
or the address it is bound to (with any port), and refuses with 403 a request to another name,
which is a page whose name was pointed at the machine (DNS rebinding). It refuses with 403 a
change (`POST`, `DELETE`) from a page whose origin is neither one of `--cors` nor the server's
own, and a `POST` whose body is not `application/json` with 415, so that no page can start a run
behind the reader's back.

## CORS

A page on another site, as Studio's web application is, can read the server only where the server
allows its origin:

```bash
voxstrata serve results/ --cors https://matthiaskoenig.github.io
```

`--cors` takes origins: a scheme (`http` or `https`), a host and a port, with no path and no
trailing slash. The server writes each as a browser sends it, the scheme and the host in lowercase
and without the scheme's default port (`https://U.GitHub.IO:443` is `https://u.github.io`), and
refuses one that is no origin. Several are listed after the one flag. Without `--cors` a browser
refuses the reads of a page of another origin. The server answers the preflight of a page that asks
for the private network as well, and a refused token with the CORS headers, so that the page can
tell it from a network failure.

## TLS

The server speaks plain HTTP/1.1. For a server on another machine reached from an `https` page, run
a reverse proxy that holds the certificate. With [Caddy](https://caddyserver.com), a Caddyfile of
five lines:

```text
voxstrata.example.org {
    reverse_proxy 127.0.0.1:8787 {
        header_up Host {upstream_hostport}
    }
}
```

Caddy gets a certificate for the name and proxies to the server, which stays on `127.0.0.1`.
`header_up Host` gives the server the host it listens on, as a server on a loopback address answers
no other name. Anyone who reaches the proxy reaches the server, so keep its token (made at the
start, or `--token`); the proxy passes the `Authorization` header on. Caddy sends an event stream
(`text/event-stream`) on as it comes, so the proxy needs no option for it. Start the server with
`--cors <origin of Studio's site>`, and open Studio with
`?server=https://voxstrata.example.org/#token=<token>`.

The proxy also speaks HTTP/2 with the browser, which carries every request to one origin over one
connection. Over HTTP/1.1, as to the server directly, a browser opens at most six connections per
origin, and the open event stream holds one of them, so the page's reads of the store share five.
