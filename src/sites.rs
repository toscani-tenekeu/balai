//! Web servers on this machine: the folders they serve and the programs they hand requests to.

use std::collections::{HashMap, HashSet};
use std::sync::Mutex;

use serde::Serialize;

use crate::re;
use crate::sys::{Opts, has, lines, read_text, run};
use crate::util::{encode_uri_component, now_ms};

/// A folder a web server sends to visitors, and the address it is reached at.
#[derive(Serialize, Clone, Debug)]
pub struct WebRoot {
    pub server: &'static str,
    pub site: String,
    pub scheme: &'static str,
    /// The folder as written in the configuration.
    pub declared: String,
    /// The same folder with links resolved.
    pub dir: String,
    /// The address the folder is reached at, such as / or /static.
    pub mount: String,
    pub logs: Vec<String>,
}

/// A site address that nginx, Apache or Caddy hands to a program listening on this server.
#[derive(Serialize, Clone, Debug)]
pub struct WebProxy {
    pub site: String,
    pub scheme: &'static str,
    pub path: String,
    pub port: u16,
}

/// Releases of a site deployed side by side, with a link pointing at the one that is live.
#[derive(Serialize, Clone, Debug)]
pub struct ReleaseSet {
    pub site: String,
    pub link: String,
    pub dir: String,
    pub current: String,
    /// Every release folder other than the live one, newest first.
    pub others: Vec<String>,
}

pub fn within(path: &str, parent: &str) -> bool {
    path == parent || (path.starts_with(parent) && path[parent.len()..].starts_with('/'))
}

fn resolved(path: &str) -> Option<String> {
    let real = std::fs::canonicalize(path).ok()?;
    real.is_dir().then(|| real.to_string_lossy().into_owned())
}

fn dirname(path: &str) -> String {
    match path.rfind('/') {
        Some(0) => "/".into(),
        Some(i) => path[..i].into(),
        None => ".".into(),
    }
}

fn basename(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

fn trim_slashes(path: &str) -> &str {
    path.trim_end_matches('/')
}

#[derive(Debug)]
struct Directive {
    name: String,
    args: Vec<String>,
    block: Option<Vec<Directive>>,
}

/// Reads nginx configuration syntax: words, quoted strings, comments, `;` and blocks.
fn parse_nginx(text: &str) -> Vec<Directive> {
    let mut tokens: Vec<String> = Vec::new();
    for m in re!(r#"#[^\n]*|"((?:[^"\\]|\\.)*)"|'((?:[^'\\]|\\.)*)'|([{};])|([^\s{};"'#]+)"#).captures_iter(text) {
        if m[0].starts_with('#') {
            continue;
        }
        let token = m.get(1).or(m.get(2)).or(m.get(3)).or(m.get(4)).map_or("", |t| t.as_str());
        tokens.push(token.to_string());
    }
    fn block(tokens: &[String], index: &mut usize) -> Vec<Directive> {
        let mut list = Vec::new();
        let mut words: Vec<String> = Vec::new();
        while *index < tokens.len() {
            let token = &tokens[*index];
            *index += 1;
            match token.as_str() {
                ";" => {
                    if !words.is_empty() {
                        list.push(Directive { name: words[0].clone(), args: words[1..].to_vec(), block: None });
                    }
                    words.clear();
                }
                "{" => {
                    let name = words.first().cloned().unwrap_or_default();
                    let args = words.get(1..).map(<[String]>::to_vec).unwrap_or_default();
                    let inner = block(tokens, index);
                    list.push(Directive { name, args, block: Some(inner) });
                    words.clear();
                }
                "}" => return list,
                _ => words.push(token.clone()),
            }
        }
        list
    }
    let mut index = 0;
    block(&tokens, &mut index)
}

fn site_name(names: &[String]) -> String {
    names
        .iter()
        .find(|n| n.as_str() != "_" && n.as_str() != "localhost" && !n.starts_with('~'))
        .cloned()
        .unwrap_or_else(|| "Default site".into())
}

const HANDS_OFF: [&str; 5] = ["proxy_pass", "return", "fastcgi_pass", "uwsgi_pass", "grpc_pass"];

/// Locations that hand requests to a program instead of reading files from disk.
fn hands_off(list: &[Directive]) -> bool {
    list.iter().any(|e| HANDS_OFF.contains(&e.name.as_str()))
}

fn first_arg<'a>(list: &'a [Directive], name: &str) -> Option<&'a str> {
    list.iter().find(|i| i.name == name).and_then(|i| i.args.first()).map(String::as_str)
}

struct Server<'a> {
    site: String,
    scheme: &'static str,
    logs: Vec<String>,
    roots: &'a mut Vec<WebRoot>,
}

impl Server<'_> {
    fn add(&mut self, declared: &str, mount: &str) {
        if !declared.starts_with('/') || declared.contains('$') {
            return;
        }
        let tidy = match trim_slashes(declared) {
            "" => "/",
            t => t,
        };
        if let Some(dir) = resolved(tidy).filter(|d| d != "/") {
            self.roots.push(WebRoot {
                server: "nginx",
                site: self.site.clone(),
                scheme: self.scheme,
                declared: tidy.into(),
                dir,
                mount: mount.into(),
                logs: self.logs.clone(),
            });
        }
    }

    fn locations(&mut self, list: &[Directive], inherited: Option<&str>, server_root: Option<&str>) {
        for item in list {
            let Some(inner) = item.block.as_ref().filter(|_| item.name == "location") else { continue };
            let modifier = if item.args.len() > 1 { item.args[0].as_str() } else { "" };
            let path = item.args.last().map_or("/", String::as_str);
            let root = first_arg(inner, "root");
            let alias = first_arg(inner, "alias");
            let regex = modifier == "~" || modifier == "~*";
            if !hands_off(inner) && path == "/" && modifier.is_empty() {
                if let Some(root) = root.filter(|r| Some(*r) != server_root) {
                    self.add(root, "/");
                }
            } else if !hands_off(inner) {
                // With root, the address is appended to the folder; only the part under the location is served.
                let served = root.or(if alias.is_some() { None } else { inherited });
                let folder = if modifier == "=" { dirname(path) } else { path.to_string() };
                match served {
                    Some(served) if !regex && Some(served) != server_root => {
                        self.add(&format!("{}{folder}", trim_slashes(served)), &folder);
                    }
                    _ => {
                        if let (Some(root), true) = (root, regex) {
                            self.add(root, "/");
                        }
                    }
                }
                if let (Some(alias), false) = (alias, regex) {
                    let alias = if modifier == "=" { dirname(alias) } else { alias.to_string() };
                    self.add(&alias, &folder);
                }
            }
            self.locations(inner, root.or(inherited), server_root);
        }
    }
}

fn local_port(target: &str) -> Option<u16> {
    re!(r"^https?://(?:127\.0\.0\.1|localhost|\[::1\]|0\.0\.0\.0):(\d+)").captures(target).and_then(|c| c[1].parse().ok())
}

fn nginx_server(block: &[Directive], roots: &mut Vec<WebRoot>, proxies: &mut Vec<WebProxy>) {
    let names: Vec<String> = block.iter().filter(|i| i.name == "server_name").flat_map(|i| i.args.clone()).collect();
    let listens: Vec<&String> = block.iter().filter(|i| i.name == "listen").flat_map(|i| &i.args).collect();
    let scheme = if listens.iter().any(|a| a.as_str() == "ssl" || a.ends_with("443")) { "https" } else { "http" };
    let logs: Vec<String> = block
        .iter()
        .filter(|i| i.name == "access_log")
        .filter_map(|i| i.args.first())
        .filter(|a| a.as_str() != "off")
        .cloned()
        .collect();
    let site = site_name(&names);

    // Locations handed to a local program: proxy_pass http://127.0.0.1:3000 and the like.
    fn collect(list: &[Directive], path: &str, site: &str, scheme: &'static str, proxies: &mut Vec<WebProxy>) {
        for item in list {
            if item.name == "proxy_pass"
                && let Some(port) = item.args.first().and_then(|a| local_port(a))
            {
                proxies.push(WebProxy { site: site.into(), scheme, path: path.into(), port });
            }
            if item.name == "location"
                && let Some(inner) = &item.block
            {
                collect(inner, item.args.last().map_or(path, String::as_str), site, scheme, proxies);
            }
        }
    }
    collect(block, "/", &site, scheme, proxies);

    let mut server = Server { site, scheme, logs, roots };
    let server_root = first_arg(block, "root");
    let top = block.iter().find(|i| i.name == "location" && i.args.len() == 1 && i.args[0] == "/");
    if let Some(root) = server_root
        && !top.and_then(|t| t.block.as_ref()).is_some_and(|b| hands_off(b))
    {
        server.add(root, "/");
    }
    server.locations(block, server_root, server_root);
}

async fn nginx_roots(proxies: &mut Vec<WebProxy>) -> Vec<WebRoot> {
    if !has("nginx") {
        return Vec::new();
    }
    let result = run(&["nginx", "-T"], Opts::secs(20)).await;
    if result.stdout.is_empty() {
        return Vec::new();
    }
    let mut roots = Vec::new();
    fn servers(list: &[Directive], roots: &mut Vec<WebRoot>, proxies: &mut Vec<WebProxy>) {
        for item in list {
            match &item.block {
                Some(block) if item.name == "server" => nginx_server(block, roots, proxies),
                Some(block) => servers(block, roots, proxies),
                None => {}
            }
        }
    }
    servers(&parse_nginx(&result.stdout), &mut roots, proxies);
    roots
}

fn apache_files() -> Vec<String> {
    let mut files = vec!["/etc/apache2/apache2.conf".to_string(), "/etc/httpd/conf/httpd.conf".to_string()];
    for dir in ["/etc/apache2/sites-enabled", "/etc/httpd/conf.d"] {
        if let Ok(entries) = std::fs::read_dir(dir) {
            for entry in entries.flatten() {
                files.push(format!("{dir}/{}", entry.file_name().to_string_lossy()));
            }
        }
    }
    files
}

fn apache_unquote(value: &str) -> String {
    let value = value.strip_prefix('"').unwrap_or(value);
    let value = value.strip_suffix('"').unwrap_or(value);
    value.replace("${APACHE_LOG_DIR}", "/var/log/apache2")
}

fn apache_roots() -> Vec<WebRoot> {
    if !has("apache2") && !has("httpd") && !has("apachectl") {
        return Vec::new();
    }
    struct Host {
        names: Vec<String>,
        scheme: &'static str,
        logs: Vec<String>,
        dirs: Vec<(String, String)>,
    }
    let mut roots = Vec::new();
    for file in apache_files() {
        let mut host: Option<Host> = None;
        for line in lines(&read_text(&file)) {
            if line.starts_with('#') {
                continue;
            }
            if let Some(open) = re!(r"(?i)^<VirtualHost\s+([^>]*)>").captures(&line) {
                let scheme = if open[1].contains(":443") { "https" } else { "http" };
                host = Some(Host { names: vec![], scheme, logs: vec![], dirs: vec![] });
                continue;
            }
            if re!(r"(?i)^</VirtualHost>").is_match(&line) {
                if let Some(h) = host.take() {
                    for (declared, mount) in h.dirs {
                        if let Some(dir) = resolved(&declared).filter(|d| d != "/") {
                            roots.push(WebRoot {
                                server: "apache",
                                site: site_name(&h.names),
                                scheme: h.scheme,
                                declared,
                                dir,
                                mount,
                                logs: h.logs.clone(),
                            });
                        }
                    }
                }
                continue;
            }
            let parts: Vec<&str> = re!(r"\s+").split(&line).collect();
            let Some(h) = host.as_mut() else { continue };
            let (key, rest) = (parts[0], &parts[1..]);
            if key.is_empty() {
                continue;
            }
            match key.to_lowercase().as_str() {
                "servername" | "serveralias" => h.names.extend(rest.iter().map(|s| s.to_string())),
                "documentroot" if !rest.is_empty() && !rest[0].is_empty() => h.dirs.push((apache_unquote(rest[0]), "/".into())),
                "alias" if rest.len() > 1 && !rest[0].is_empty() && !rest[1].is_empty() => {
                    h.dirs.push((apache_unquote(rest[1]), rest[0].to_string()))
                }
                "customlog" if !rest.is_empty() && apache_unquote(rest[0]).starts_with('/') => h.logs.push(apache_unquote(rest[0])),
                _ => {}
            }
        }
    }
    roots
}

fn caddy_roots() -> Vec<WebRoot> {
    let text = read_text("/etc/caddy/Caddyfile");
    if text.is_empty() {
        return Vec::new();
    }
    let mut roots = Vec::new();
    let mut depth: i64 = 0;
    let mut names: Vec<String> = Vec::new();
    for raw in text.split('\n') {
        let line = raw.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        if depth == 0 && line.ends_with('{') {
            names = re!(r"[\s,]+").split(&line[..line.len() - 1]).filter(|s| !s.is_empty()).map(String::from).collect();
        }
        if depth > 0
            && let Some(root) = re!(r"^root\s+(?:\S+\s+)?(/\S+)$").captures(line)
        {
            let stripped: Vec<String> = names.iter().map(|n| re!(r"^https?://").replace(n, "").into_owned()).collect();
            let scheme = if names.iter().any(|n| n.starts_with("http://") || n.starts_with(':')) { "http" } else { "https" };
            if let Some(dir) = resolved(&root[1]).filter(|d| d != "/") {
                roots.push(WebRoot {
                    server: "caddy",
                    site: site_name(&stripped),
                    scheme,
                    declared: root[1].to_string(),
                    dir,
                    mount: "/".into(),
                    logs: vec![],
                });
            }
        }
        depth += line.matches('{').count() as i64 - line.matches('}').count() as i64;
    }
    roots
}

static CACHED: Mutex<Option<(i64, Vec<WebRoot>)>> = Mutex::new(None);

/// Every folder that nginx, Apache or Caddy serves, read from their configuration.
pub async fn web_roots() -> Vec<WebRoot> {
    if let Some((at, roots)) = CACHED.lock().unwrap().as_ref()
        && now_ms() - at < 60_000
    {
        return roots.clone();
    }
    let mut proxies = Vec::new();
    let mut all = nginx_roots(&mut proxies).await;
    all.extend(apache_roots());
    all.extend(caddy_roots());
    let mut seen = HashSet::new();
    let roots: Vec<WebRoot> = all.into_iter().filter(|r| seen.insert(format!("{}|{}|{}", r.site, r.dir, r.mount))).collect();
    *CACHED.lock().unwrap() = Some((now_ms(), roots.clone()));
    roots
}

/// The web root that serves a file, preferring the most specific one.
pub fn root_serving<'a>(roots: &'a [WebRoot], file: &str) -> Option<&'a WebRoot> {
    roots.iter().filter(|r| within(file, &r.dir)).max_by_key(|r| r.dir.len())
}

/// The address a file under a web root is reached at.
pub fn address_of(root: &WebRoot, file: &str) -> (String, String) {
    let rest: Vec<String> = file[root.dir.len().min(file.len())..].split('/').map(encode_uri_component).collect();
    let mut path = format!("{}{}", trim_slashes(&root.mount), rest.join("/"));
    if path.is_empty() {
        path = "/".into();
    }
    (format!("{}://{}{}", root.scheme, root.site, path), path)
}

fn mtime(path: &str) -> f64 {
    std::fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0.0, |d| d.as_secs_f64())
}

/// Sites deployed as releases side by side (releases/<id>, with a "current" link to one of them).
/// Found by following the links in each web root's path.
pub fn release_sets(roots: &[WebRoot]) -> Vec<ReleaseSet> {
    let mut sets: Vec<ReleaseSet> = Vec::new();
    let mut known: HashMap<String, ()> = HashMap::new();
    for root in roots {
        let parts: Vec<&str> = root.declared.split('/').filter(|p| !p.is_empty()).collect();
        for index in 1..=parts.len() {
            let link = format!("/{}", parts[..index].join("/"));
            let Ok(meta) = std::fs::symlink_metadata(&link) else { break };
            if !meta.file_type().is_symlink() {
                continue;
            }
            let Ok(target) = std::fs::canonicalize(&link) else { break };
            let target = target.to_string_lossy().into_owned();
            let dir = dirname(&target);
            if dir == "/" || known.contains_key(&dir) {
                break;
            }
            if !re!(r"(?i)^(releases?|versions?|builds?|deploys?|deployments?)$").is_match(basename(&dir)) && dirname(&dir) != dirname(&link) {
                break;
            }
            let Ok(entries) = std::fs::read_dir(&dir) else { break };
            let mut others: Vec<String> = entries
                .flatten()
                .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
                .map(|e| format!("{dir}/{}", e.file_name().to_string_lossy()))
                .filter(|p| *p != target)
                .collect();
            if others.is_empty() {
                break;
            }
            others.sort_by(|a, b| mtime(b).total_cmp(&mtime(a)));
            known.insert(dir.clone(), ());
            sets.push(ReleaseSet { site: root.site.clone(), link, dir, current: target, others });
            break;
        }
    }
    sets
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nginx_config() {
        let tmp = std::env::temp_dir().join(format!("balai-sites-{}", std::process::id()));
        let site = tmp.join("site");
        std::fs::create_dir_all(site.join("static")).unwrap();
        std::fs::create_dir_all(tmp.join("media")).unwrap();
        let s = site.to_string_lossy();
        let m = tmp.join("media").to_string_lossy().into_owned();
        let text = format!(
            "# comment\nhttp {{ server {{ listen 443 ssl; server_name _ example.org; root {s}/; access_log /var/log/x.log;\n\
             location /static {{ }}\n location /media/ {{ alias {m}/; }}\n location /api {{ proxy_pass http://127.0.0.1:3000; }} }} }}"
        );
        let mut roots = Vec::new();
        let mut proxies = Vec::new();
        for item in parse_nginx(&text) {
            for inner in item.block.unwrap() {
                nginx_server(inner.block.as_ref().unwrap(), &mut roots, &mut proxies);
            }
        }
        assert_eq!(proxies.len(), 1);
        assert_eq!((proxies[0].path.as_str(), proxies[0].port, proxies[0].scheme), ("/api", 3000, "https"));
        let mounts: Vec<(&str, &str)> = roots.iter().map(|r| (r.mount.as_str(), r.site.as_str())).collect();
        assert_eq!(mounts, [("/", "example.org"), ("/media/", "example.org")]);
        let (url, path) = address_of(&roots[0], &format!("{}/a b.txt", roots[0].dir));
        assert_eq!((url.as_str(), path.as_str()), ("https://example.org/a%20b.txt", "/a%20b.txt"));
        std::fs::remove_dir_all(&tmp).ok();
    }
}
