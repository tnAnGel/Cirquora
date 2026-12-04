# Utiliser le pool avec d'autres logiciels

> Traduit de l'original anglais ; en cas de divergence, la version anglaise fait foi.

Comment diriger d'autres programmes vers les points de terminaison de Cirquora, et comment utiliser tout le pool depuis un script. Les exemples supposent les points de terminaison `127.0.0.1:10801`, `127.0.0.1:10802`, ... (SOCKS5) et `127.0.0.1:10803` (HTTP CONNECT).

**État de la vérification.** Les exemples `curl` ont été exécutés sur un pool Tor réel. Les recettes Firefox, Chrome, Python, Node, proxychains et Docker suivent le comportement documenté de ces outils mais n'ont **pas été exécutées** pour ce guide ; si l'une ne fonctionne pas, voir le [dépannage](troubleshooting.md).

## Sommaire

- [Obtenir la liste](#obtenir-la-liste)
- [Règles importantes](#règles-importantes)
- [curl](#curl)
- [Firefox](#firefox)
- [Chrome et Chromium](#chrome-et-chromium)
- [Python (requests)](#python-requests)
- [Node.js](#nodejs)
- [proxychains](#proxychains)
- [Applications dans des conteneurs Docker](#applications-dans-des-conteneurs-docker)
- [Répartir le travail sur le pool](#répartir-le-travail-sur-le-pool)
- [Obtenir une nouvelle IP depuis votre script](#obtenir-une-nouvelle-ip-depuis-votre-script)

## Obtenir la liste

- Interface : Proxies -> Actions -> **Export pool as list...** (format URL ou `host:port`). L'onglet **For apps** de la même boîte de dialogue fournit des extraits prêts à copier pour curl, Python requests, Node.js, Firefox, Chrome / Edge et proxychains, pour le point de terminaison au port le plus bas.
- CLI : `cirquora list --json` fournit les ports ; pour construire des URL :

```sh
cirquora --json list | python3 -c 'import json,sys; [print("socks5://127.0.0.1:%d" % p["config"]["listen_port"]) for p in json.load(sys.stdin) if p["config"]["protocol"]=="socks5"]'
```

## Règles importantes

1. **Utilisez `socks5h`, pas `socks5`**, partout où l'outil fait la distinction. `socks5h` envoie le nom d'hôte au proxy, qui est ainsi résolu au niveau du relais de sortie. Avec `socks5` simple, de nombreuses bibliothèques résolvent le nom sur votre machine, ce qui fait fuiter la requête de résolution et peut casser les connexions vers des noms que seul Tor sait résoudre.
2. Le proxy ne gère que **TCP**. UDP (QUIC, de nombreux jeux, DNS sur UDP) ne passe pas.
3. Un point de terminaison proxy est lié à `127.0.0.1`. Seuls les programmes de la même machine (même espace de noms réseau) peuvent l'utiliser, sauf si vous avez délibérément activé l'[accès externe](security.md).
4. Un point de terminaison = une clé d'isolation. Les connexions passant par le même point de terminaison peuvent partager des circuits et donc l'IP de sortie ; utilisez des points de terminaison différents pour obtenir des IP de sortie différentes.
5. Un point de terminaison arrêté refuse les connexions. Il n'y a aucun repli vers votre connexion directe.
6. N'exécutez pas un programme qui doit rester anonyme derrière un proxy qu'il peut contourner. En mode pool de proxys, Cirquora n'empêche pas les fuites provenant du programme lui-même ([modèle de sécurité](security.md)).
7. Pour les programmes qui n'ont aucun réglage de proxy, ou dont vous ne pouvez pas être sûr qu'ils le respectent, le [mode système complet](system-mode.md) expérimental fait passer tout l'ordinateur par Tor à la place (il n'a pas de points de terminaison par programme ; l'UDP et l'IPv6 sont bloqués ; vérifié uniquement dans un laboratoire de conteneurs Linux). Ne le combinez pas avec un programme configuré pour utiliser un point de terminaison.

## curl

```sh
# point de terminaison SOCKS5, nom d'hôte résolu à la sortie
curl --socks5-hostname 127.0.0.1:10801 https://check.torproject.org/api/ip
# équivalent
curl -x socks5h://127.0.0.1:10801 https://api.ipify.org
# point de terminaison HTTP CONNECT
curl -x http://127.0.0.1:10803 https://api.ipify.org
# point de terminaison avec authentification (points de terminaison externes uniquement)
curl -x socks5h://USER:PASSWORD@192.0.2.10:10801 https://api.ipify.org
```

Variables d'environnement utilisées par de nombreux outils : `ALL_PROXY=socks5h://127.0.0.1:10801` (curl, git, de nombreuses CLI), `HTTPS_PROXY=http://127.0.0.1:10803`.

## Firefox

Settings -> General -> Network Settings -> **Manual proxy configuration** : SOCKS Host `127.0.0.1`, Port `10801`, **SOCKS v5**, et cochez **Proxy DNS when using SOCKS v5**. Laissez vides les champs HTTP/HTTPS. Pour plusieurs IP de sortie, utilisez des profils Firefox distincts (`firefox -P`), chacun avec son propre point de terminaison. C'est un navigateur passant par un proxy, pas Tor Browser : il conserve son empreinte et ses cookies habituels.

## Chrome et Chromium

```sh
chrome --proxy-server="socks5://127.0.0.1:10801" --user-data-dir=/tmp/profile-a
```

Avec le schéma `socks5://`, Chrome résout les noms d'hôte via le proxy. Utilisez un `--user-data-dir` distinct par instance, et un point de terminaison différent par instance. Chrome ignore par défaut les réglages de proxy pour certaines adresses locales ; n'ajoutez `--proxy-bypass-list="<-loopback>"` que si vous avez réellement besoin que les destinations en boucle locale passent par le proxy.

## Python (requests)

```sh
pip install "requests[socks]"
```

```python
import requests

def via(port: int) -> requests.Session:
    s = requests.Session()
    s.proxies = {
        "http": f"socks5h://127.0.0.1:{port}",
        "https": f"socks5h://127.0.0.1:{port}",
    }
    return s

print(via(10801).get("https://api.ipify.org", timeout=30).text)
```

Utilisez `socks5h://` (avec le `h`), sinon `requests` résout les noms localement. Pour `aiohttp`, utilisez `aiohttp_socks.ProxyConnector.from_url("socks5://127.0.0.1:10801", rdns=True)`.

## Node.js

```sh
npm install socks-proxy-agent
```

```js
import { SocksProxyAgent } from "socks-proxy-agent";
import https from "node:https";

const agent = new SocksProxyAgent("socks5h://127.0.0.1:10801");
https.get("https://api.ipify.org", { agent }, (res) => res.pipe(process.stdout));
```

Pour le `fetch` global (undici), utilisez le `ProxyAgent` d'`undici` avec le point de terminaison HTTP CONNECT (`http://127.0.0.1:10803`).

## proxychains

`/etc/proxychains.conf` (proxychains-ng) :

```ini
strict_chain
proxy_dns
[ProxyList]
socks5 127.0.0.1 10801
```

```sh
proxychains4 -q curl https://api.ipify.org
```

`proxy_dns` fait résoudre les noms par l'outil via le proxy. proxychains fonctionne en préchargeant une bibliothèque ; il ne fonctionne donc pas avec les programmes liés statiquement ni avec certains binaires macOS durcis.

## Applications dans des conteneurs Docker

Un point de terminaison sur `127.0.0.1` de l'hôte n'est **pas accessible depuis l'espace de noms réseau d'un conteneur**. Options :

- **Linux, réseau hôte :** `docker run --network host ...` place le conteneur dans l'espace de noms de l'hôte, de sorte que `socks5h://127.0.0.1:10801` fonctionne. Cela supprime aussi l'isolation réseau de ce conteneur.
- **Réseau bridge :** donnez au point de terminaison une adresse d'écoute hors boucle locale (par exemple la passerelle du bridge Docker `172.17.0.1`) avec `allow_external: true` **et** une authentification (voir [configuration](configuration.md#champs-des-points-de-terminaison)), et utilisez `socks5h://USER:PASSWORD@172.17.0.1:10801` dans le conteneur. Restreignez le pare-feu de l'hôte pour que seul le réseau Docker puisse atteindre ce port. Cela expose le proxy à tous les conteneurs de ce bridge.
- **Exécutez Cirquora dans un conteneur** et placez les applications dans le même espace de noms réseau (`--network container:cirquora`), ce qui garde les points de terminaison en boucle locale.

Le conteneur propre à Cirquora est décrit dans [premiers pas](getting-started.md#docker).

## Répartir le travail sur le pool

Un tourniquet (round-robin) sur les points de terminaison donne à chaque worker sa propre IP de sortie :

```python
import itertools, requests

PORTS = range(10801, 10821)                      # 20 points de terminaison
cycle = itertools.cycle(PORTS)

def fetch(url):
    port = next(cycle)
    p = f"socks5h://127.0.0.1:{port}"
    return requests.get(url, proxies={"http": p, "https": p}, timeout=60)
```

Gardez une concurrence modérée par point de terminaison : chaque point de terminaison a un plafond de connexions (`limits.max_connections_per_endpoint`, 512 par défaut) et tout le pool partage `limits.max_connections_total` (8192 par défaut) ; les connexions au-delà du plafond sont refusées. Soyez attentif au réseau Tor et aux sites que vous contactez ([utilisation responsable](README.md#utilisation-responsable)).

## Obtenir une nouvelle IP depuis votre script

CLI (fonctionne pour un démon sur la même machine) :

```sh
cirquora rotate pool-1            # attend que la nouvelle IP unique soit observée
cirquora rotate --all
cirquora --json rotate pool-1     # {"results":[{"id","name","ok","old_ip","new_ip",...}]}
```

API HTTP optionnelle, si vous l'avez activée ([api.md](../../api.md)) :

```sh
curl -X POST -H "Authorization: Bearer $(cat "$DATA_DIR/api-token")" \
  http://127.0.0.1:17650/v1/proxies/p1/rotate
```

N'oubliez pas que les connexions existantes conservent leur ancien circuit ; ouvrez une nouvelle connexion après la rotation.
