//! Read-only source observations from one GitHub PR. These are not verified records.

use crate::{fail, schema::exact_commit, Result};
use serde::{de::DeserializeOwned, Deserialize};
use std::collections::BTreeSet;
use std::fs::{self, File};
use std::io::Read;
use std::net::Ipv6Addr;
use std::path::Path;
use std::process::{Command, Stdio};

const PAGE_SIZE: usize = 100;
const MAX_PAGES: usize = 10;
const MAX_RESPONSE_BYTES: usize = 2 * 1024 * 1024;
const MAX_CHECK_SUITES: usize = 1_000;

#[derive(Clone, Copy, Debug, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Revision {
    /// Use the merge commit of a merged PR, or the head of an unmerged PR.
    #[default]
    Auto,
    Head,
    Merge,
}

#[derive(Debug, Deserialize)]
pub struct Account {
    pub id: u64,
    pub login: String,
}

#[derive(Debug, Deserialize)]
pub struct IssueComment {
    pub id: u64,
    pub user: Option<Account>,
    pub body: String,
    pub html_url: String,
    pub issue_url: String,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Deserialize)]
pub struct Review {
    pub id: u64,
    pub user: Option<Account>,
    pub body: Option<String>,
    pub state: String,
    #[serde(deserialize_with = "Deserialize::deserialize")]
    pub commit_id: Option<String>,
    pub html_url: String,
    pub pull_request_url: String,
    pub submitted_at: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct InlineComment {
    pub id: u64,
    pub user: Option<Account>,
    pub body: String,
    pub html_url: String,
    pub pull_request_url: String,
    pub created_at: String,
    pub updated_at: String,
    pub pull_request_review_id: Option<u64>,
    pub in_reply_to_id: Option<u64>,
    pub path: String,
    pub diff_hunk: String,
    pub commit_id: String,
    pub original_commit_id: String,
    pub line: Option<u64>,
    pub original_line: Option<u64>,
    pub side: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct CheckRun {
    pub id: u64,
    pub head_sha: String,
    pub check_suite: Option<CheckRunSuite>,
    pub name: String,
    pub status: String,
    pub conclusion: Option<String>,
    pub html_url: Option<String>,
    pub details_url: Option<String>,
    pub started_at: Option<String>,
    pub completed_at: Option<String>,
    pub app: Option<CheckApp>,
    pub output: CheckOutput,
}

#[derive(Debug, Deserialize)]
pub struct CheckRunSuite {
    pub id: Option<u64>,
}

#[derive(Debug, Deserialize)]
pub struct CheckApp {
    pub id: u64,
    pub slug: Option<String>,
    pub owner: Option<CheckAppOwner>,
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
pub enum CheckAppOwner {
    User(Account),
    Enterprise { id: u64, slug: String },
}

#[derive(Debug, Deserialize)]
pub struct CheckOutput {
    pub title: Option<String>,
    pub summary: Option<String>,
    pub text: Option<String>,
}

#[derive(Debug)]
pub struct Snapshot {
    pub repository: String,
    pub repository_id: u64,
    pub number: u32,
    pub pull_id: u64,
    pub author: Option<Account>,
    pub title: String,
    pub body: Option<String>,
    pub html_url: String,
    pub created_at: String,
    pub updated_at: String,
    pub merged: bool,
    pub head_sha: String,
    /// The API may report a test merge SHA for an unmerged PR.
    pub merge_commit_sha: Option<String>,
    pub selected_sha: String,
    pub issue_comments: Vec<IssueComment>,
    pub reviews: Vec<Review>,
    pub inline_comments: Vec<InlineComment>,
    pub check_runs: Vec<CheckRun>,
}

#[derive(Deserialize)]
struct Pull {
    id: u64,
    number: u32,
    user: Option<Account>,
    title: String,
    body: Option<String>,
    url: String,
    html_url: String,
    created_at: String,
    updated_at: String,
    merged: bool,
    head: Head,
    merge_commit_sha: Option<String>,
    base: Base,
}

#[derive(Deserialize)]
struct Head {
    sha: String,
}

#[derive(Deserialize)]
struct Base {
    repo: Repository,
}

#[derive(Deserialize)]
struct Repository {
    id: u64,
    full_name: String,
}

#[derive(Deserialize)]
struct Target {
    repository: String,
    number: u32,
    #[serde(default)]
    revision: Revision,
}

#[derive(Clone, Copy, Debug)]
enum HttpHost<'a> {
    Name(&'a str),
    Ipv6(Ipv6Addr),
}

impl PartialEq for HttpHost<'_> {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Name(left), Self::Name(right)) => left.eq_ignore_ascii_case(right),
            (Self::Ipv6(left), Self::Ipv6(right)) => left == right,
            _ => false,
        }
    }
}

impl Eq for HttpHost<'_> {}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct HttpOrigin<'a> {
    scheme: &'static str,
    host: HttpHost<'a>,
    port: u16,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ApiUrl<'a> {
    origin: Option<HttpOrigin<'a>>,
    path: &'a str,
}

impl<'a> ApiUrl<'a> {
    fn parse(url: &'a str) -> Option<Self> {
        if url.contains(['?', '#', '\\'])
            || url
                .bytes()
                .any(|b| b.is_ascii_whitespace() || b.is_ascii_control())
        {
            return None;
        }
        if url.starts_with('/') {
            return (!url.starts_with("//")).then_some(Self {
                origin: None,
                path: url,
            });
        }
        let (scheme, rest) = url.split_once("://")?;
        let (scheme, default_port) = if scheme.eq_ignore_ascii_case("https") {
            ("https", 443)
        } else if scheme.eq_ignore_ascii_case("http") {
            ("http", 80)
        } else {
            return None;
        };
        let (authority, path) = rest.split_at(rest.find('/')?);
        let (host, port) = if let Some(ipv6) = authority.strip_prefix('[') {
            let (address, tail) = ipv6.split_once(']')?;
            let host = HttpHost::Ipv6(address.parse().ok()?);
            let port = if tail.is_empty() {
                None
            } else {
                Some(tail.strip_prefix(':')?)
            };
            (host, port)
        } else {
            let (host, port) = authority
                .split_once(':')
                .map_or((authority, None), |(host, port)| (host, Some(port)));
            if host.is_empty()
                || !host
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-'))
            {
                return None;
            }
            (HttpHost::Name(host), port)
        };
        let port = match port {
            Some(port) if port.bytes().all(|b| b.is_ascii_digit()) => port.parse().ok()?,
            Some(_) => return None,
            None => default_port,
        };
        Some(Self {
            origin: Some(HttpOrigin { scheme, host, port }),
            path,
        })
    }
}

impl Target {
    fn validate(&self) -> Result<()> {
        let valid_owner = |s: &str| {
            s.len() <= 39
                && s.starts_with(|c: char| c.is_ascii_alphanumeric())
                && !s.contains("..")
                && !s.ends_with('.')
                && s.bytes()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-' | b'.'))
        };
        let valid_repo = |s: &str| {
            !s.is_empty()
                && s.len() <= 100
                && !matches!(s, "." | "..")
                && s.bytes()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-' | b'.'))
        };
        if self.number == 0
            || !self
                .repository
                .split_once('/')
                .is_some_and(|(owner, repo)| valid_owner(owner) && valid_repo(repo))
        {
            return fail("expected one GitHub owner/repo and a positive PR number");
        }
        Ok(())
    }

    fn validate_pull<'a>(&self, pull: &'a Pull) -> Result<ApiUrl<'a>> {
        if pull.number != self.number
            || !pull
                .base
                .repo
                .full_name
                .eq_ignore_ascii_case(&self.repository)
        {
            return fail("GitHub pull response does not match the requested repository and number");
        }
        if pull.merged && pull.merge_commit_sha.is_none() {
            return fail("merged GitHub pull has no merge commit SHA");
        }
        if !exact_commit(&pull.head.sha)
            || pull
                .merge_commit_sha
                .as_deref()
                .is_some_and(|sha| !exact_commit(sha))
        {
            return fail("GitHub pull response does not contain full revision SHAs");
        }
        let expected_path = format!("/repos/{}/pulls/{}", pull.base.repo.full_name, self.number);
        let mut api_root =
            ApiUrl::parse(&pull.url).ok_or("GitHub pull response has an invalid API URL")?;
        api_root.path = api_root
            .path
            .strip_suffix(&expected_path)
            .ok_or("GitHub pull API URL does not match the requested repository and number")?;
        Ok(api_root)
    }

    fn selected_sha<'a>(&self, pull: &'a Pull) -> Result<&'a str> {
        match self.revision {
            Revision::Head => Ok(&pull.head.sha),
            Revision::Auto if !pull.merged => Ok(&pull.head.sha),
            Revision::Auto | Revision::Merge if pull.merged => pull
                .merge_commit_sha
                .as_deref()
                .ok_or_else(|| "merged GitHub pull has no merge commit SHA".into()),
            _ => fail("merge revision requested for an unmerged GitHub pull"),
        }
    }
}

/// Fetch via the local GitHub CLI. Uses its configured credentials, never a shell.
pub fn fetch(repository: &str, number: u32, revision: Revision) -> Result<Snapshot> {
    let target = Target {
        repository: repository.into(),
        number,
        revision,
    };
    collect(target, |_, endpoint| gh_get(endpoint))
}

/// Read saved JSON response bodies, applying the same validation as a live fetch.
pub fn replay(directory: impl AsRef<Path>) -> Result<Snapshot> {
    let directory = directory.as_ref();
    let read = |name: &str| {
        let path = directory.join(name);
        if !fs::metadata(&path)?.is_file() {
            return fail("fixture response must be a regular file");
        }
        bounded_read(File::open(path)?)
    };
    let target = response("snapshot.json", read("snapshot.json"))?;
    collect(target, |name, _| read(name))
}

fn bounded_read(reader: impl Read) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    reader
        .take(MAX_RESPONSE_BYTES as u64 + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() > MAX_RESPONSE_BYTES {
        return fail("GitHub response exceeds the 2 MiB limit");
    }
    Ok(bytes)
}

fn gh_get(endpoint: &str) -> Result<Vec<u8>> {
    let mut child = Command::new("gh")
        .args([
            "api",
            "--method",
            "GET",
            "-H",
            "Accept: application/vnd.github+json",
            "-H",
            "X-GitHub-Api-Version: 2022-11-28",
            endpoint,
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let bytes = bounded_read(child.stdout.take().expect("stdout was piped"));
    if bytes.is_err() {
        let _ = child.kill();
    }
    let status = child.wait()?;
    let bytes = bytes?;
    if !status.success() {
        return fail(format!("gh api GET {endpoint} exited with {status}"));
    }
    Ok(bytes)
}

fn response<T: DeserializeOwned>(name: &str, bytes: Result<Vec<u8>>) -> Result<T> {
    let bytes = bytes.map_err(|e| format!("failed to fetch {name}: {e}"))?;
    serde_json::from_slice(&bytes)
        .map_err(|e| format!("invalid GitHub response {name}: {e}").into())
}

type Reader<'a> = dyn FnMut(&str, &str) -> Result<Vec<u8>> + 'a;

fn pages<T, P: DeserializeOwned>(
    read: &mut Reader<'_>,
    name: &str,
    endpoint: &str,
    source_id: impl Fn(&T) -> u64,
    mut unpack: impl FnMut(P) -> Result<(Vec<T>, Option<usize>)>,
) -> Result<Vec<T>> {
    let mut items = Vec::new();
    let mut seen = BTreeSet::new();
    let mut expected = None;
    let separator = if endpoint.contains('?') { '&' } else { '?' };
    for page in 1..=MAX_PAGES {
        let file = format!("{name}-{page}.json");
        let url = format!("{endpoint}{separator}per_page={PAGE_SIZE}&page={page}");
        let (batch, total_count) = unpack(response(&file, read(&file, &url))?)?;
        let page_len = batch.len();
        if page_len > PAGE_SIZE {
            return fail(format!("GitHub {name} page exceeds {PAGE_SIZE} items"));
        }
        if let Some(count) = total_count {
            if count > PAGE_SIZE * MAX_PAGES {
                return fail(format!("GitHub {name} exceeds the {MAX_PAGES}-page limit"));
            }
            if expected.replace(count).is_some_and(|prior| prior != count) {
                return fail(format!(
                    "GitHub {name} total_count changed during collection"
                ));
            }
        }
        for item in &batch {
            let id = source_id(item);
            if !seen.insert(id) {
                return fail(format!("GitHub {name} returned duplicate source ID {id}"));
            }
        }
        items.extend(batch);
        if let Some(count) = expected {
            if items.len() > count || (page_len < PAGE_SIZE && items.len() < count) {
                return fail(format!("GitHub {name} pages disagree with total_count"));
            }
            if items.len() == count {
                return Ok(items);
            }
        } else if page_len < PAGE_SIZE {
            return Ok(items);
        }
    }
    fail(format!(
        "GitHub {name} reached the {MAX_PAGES}-page limit before collection was complete"
    ))
}

#[derive(Deserialize)]
struct CheckPage {
    total_count: usize,
    check_runs: Vec<CheckRun>,
}

#[derive(Deserialize)]
struct CheckSuitePage {
    total_count: usize,
    check_suites: Vec<CheckSuite>,
}

#[derive(Deserialize)]
struct CheckSuite {
    id: u64,
    head_sha: String,
}

fn check_suite_page(
    read: &mut Reader<'_>,
    name: &str,
    endpoint: &str,
    selected_sha: &str,
) -> Result<CheckSuitePage> {
    let page: CheckSuitePage = response(name, read(name, endpoint))?;
    if page.total_count > MAX_CHECK_SUITES {
        return fail(format!(
            "cannot establish completeness of GitHub check runs: the selected commit has {} check suites (limit {MAX_CHECK_SUITES})",
            page.total_count
        ));
    }
    let expected_rows = usize::from(page.total_count > 0);
    if page.check_suites.len() != expected_rows {
        return fail(format!(
            "GitHub {name} has {} check suite rows, expected {expected_rows} for total_count {}",
            page.check_suites.len(),
            page.total_count
        ));
    }
    for suite in &page.check_suites {
        if !exact_commit(&suite.head_sha) {
            return fail(format!(
                "GitHub {name} check suite head SHA is not a full revision SHA"
            ));
        }
        if !suite.head_sha.eq_ignore_ascii_case(selected_sha) {
            return fail(format!(
                "GitHub {name} check suite head SHA does not match the selected commit"
            ));
        }
    }
    Ok(page)
}

fn parent_page<T>(
    items: Vec<T>,
    kind: &str,
    expected_url: ApiUrl<'_>,
    parent: impl Fn(&T) -> (u64, &str),
) -> Result<(Vec<T>, Option<usize>)> {
    for item in &items {
        let (id, url) = parent(item);
        if ApiUrl::parse(url) != Some(expected_url) {
            return fail(format!("GitHub {kind} {id} belongs to a different parent"));
        }
    }
    Ok((items, None))
}

fn collect(
    target: Target,
    mut read: impl FnMut(&str, &str) -> Result<Vec<u8>>,
) -> Result<Snapshot> {
    target.validate()?;
    let root = format!("repos/{}", target.repository);
    let pull_path = format!("{root}/pulls/{}", target.number);
    let issue_path = format!("{root}/issues/{}", target.number);
    let pull: Pull = response("pull-start.json", read("pull-start.json", &pull_path))?;
    let api_root = target.validate_pull(&pull)?;
    let pull_parent = format!(
        "{}/repos/{}/pulls/{}",
        api_root.path, pull.base.repo.full_name, target.number
    );
    let issue_parent = format!(
        "{}/repos/{}/issues/{}",
        api_root.path, pull.base.repo.full_name, target.number
    );
    let pull_url = ApiUrl {
        path: &pull_parent,
        ..api_root
    };
    let issue_url = ApiUrl {
        path: &issue_parent,
        ..api_root
    };
    let selected_sha = target.selected_sha(&pull)?.to_owned();

    let issue_comments = pages(
        &mut read,
        "issue-comments",
        &format!("{issue_path}/comments"),
        |item: &IssueComment| item.id,
        |batch| {
            parent_page(batch, "issue comment", issue_url, |item: &IssueComment| {
                (item.id, &item.issue_url)
            })
        },
    )?;
    let reviews = pages(
        &mut read,
        "reviews",
        &format!("{pull_path}/reviews"),
        |item: &Review| item.id,
        |batch: Vec<Review>| {
            for item in &batch {
                if item
                    .commit_id
                    .as_deref()
                    .is_some_and(|sha| !exact_commit(sha))
                {
                    return fail(format!(
                        "GitHub review {} commit_id is not a full revision SHA",
                        item.id
                    ));
                }
            }
            parent_page(batch, "review", pull_url, |item: &Review| {
                (item.id, &item.pull_request_url)
            })
        },
    )?;
    let inline_comments = pages(
        &mut read,
        "inline-comments",
        &format!("{pull_path}/comments"),
        |item: &InlineComment| item.id,
        |batch: Vec<InlineComment>| {
            for item in &batch {
                for (field, sha) in [
                    ("commit_id", &item.commit_id),
                    ("original_commit_id", &item.original_commit_id),
                ] {
                    if !exact_commit(sha) {
                        return fail(format!(
                            "GitHub inline comment {} {field} is not a full revision SHA",
                            item.id
                        ));
                    }
                }
            }
            parent_page(batch, "inline comment", pull_url, |item: &InlineComment| {
                (item.id, &item.pull_request_url)
            })
        },
    )?;
    let check_root = format!("{root}/commits/{}", selected_sha.to_ascii_lowercase());
    let suites_endpoint = format!("{check_root}/check-suites?per_page=1");
    let suites = check_suite_page(
        &mut read,
        "check-suites-1.json",
        &suites_endpoint,
        &selected_sha,
    )?;
    let check_runs = pages(
        &mut read,
        "check-runs",
        &format!("{check_root}/check-runs?filter=all"),
        |item: &CheckRun| item.id,
        |page: CheckPage| {
            for run in &page.check_runs {
                if !exact_commit(&run.head_sha) || !run.head_sha.eq_ignore_ascii_case(&selected_sha)
                {
                    return fail(format!(
                        "GitHub check run {} head SHA does not match the selected commit",
                        run.id
                    ));
                }
            }
            Ok((page.check_runs, Some(page.total_count)))
        },
    )?;
    let after_suites = check_suite_page(
        &mut read,
        "check-suites-end.json",
        &suites_endpoint,
        &selected_sha,
    )?;
    let suite_count = suites.total_count;
    let after_suite_count = after_suites.total_count;
    if suite_count != after_suite_count {
        return fail(format!(
            "cannot establish completeness of GitHub check runs: check suite count changed from {suite_count} to {after_suite_count} during collection"
        ));
    }
    if suite_count == 0 && !check_runs.is_empty() {
        return fail(
            "cannot establish completeness of GitHub check runs: found check runs but no check suites",
        );
    }
    if suite_count == 1 {
        let suite_id = suites.check_suites[0].id;
        let after_suite_id = after_suites.check_suites[0].id;
        if suite_id != after_suite_id {
            return fail(format!(
                "cannot establish completeness of GitHub check runs: sole check suite changed from {suite_id} to {after_suite_id} during collection"
            ));
        }
        for run in &check_runs {
            if run.check_suite.as_ref().and_then(|suite| suite.id) != Some(suite_id) {
                return fail(format!(
                    "cannot establish completeness of GitHub check runs: GitHub check run {} does not identify the sole check suite {suite_id}",
                    run.id
                ));
            }
        }
    }
    let observed_suite_ids: BTreeSet<_> = suites
        .check_suites
        .iter()
        .chain(&after_suites.check_suites)
        .map(|suite| suite.id)
        .chain(
            check_runs
                .iter()
                .filter_map(|run| run.check_suite.as_ref().and_then(|suite| suite.id)),
        )
        .collect();
    if observed_suite_ids.len() > suite_count {
        return fail(format!(
            "cannot establish completeness of GitHub check runs: responses identify {} distinct check suites, but the selected commit has {suite_count}",
            observed_suite_ids.len()
        ));
    }

    let after: Pull = response("pull-end.json", read("pull-end.json", &pull_path))?;
    let after_root = target.validate_pull(&after)?;
    if pull.id != after.id || pull.base.repo.id != after.base.repo.id || api_root != after_root {
        return fail("GitHub pull identity changed during collection");
    }
    if !pull.head.sha.eq_ignore_ascii_case(&after.head.sha) {
        return fail("GitHub pull head changed during collection");
    }
    let same_merge = match (
        pull.merge_commit_sha.as_deref(),
        after.merge_commit_sha.as_deref(),
    ) {
        (Some(before), Some(after)) => before.eq_ignore_ascii_case(after),
        (None, None) => true,
        _ => false,
    };
    if pull.merged != after.merged || (pull.merged && !same_merge) {
        return fail("GitHub pull merge revision changed during collection");
    }

    Ok(Snapshot {
        repository: pull.base.repo.full_name,
        repository_id: pull.base.repo.id,
        number: pull.number,
        pull_id: pull.id,
        author: pull.user,
        title: pull.title,
        body: pull.body,
        html_url: pull.html_url,
        created_at: pull.created_at,
        updated_at: pull.updated_at,
        merged: pull.merged,
        head_sha: pull.head.sha,
        merge_commit_sha: pull.merge_commit_sha,
        selected_sha,
        issue_comments,
        reviews,
        inline_comments,
        check_runs,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;
    use std::path::PathBuf;

    fn fixture(name: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("examples/github-snapshots")
            .join(name)
    }

    fn merged_with(
        mut read: impl FnMut(&str, &str) -> Option<Result<Vec<u8>>>,
    ) -> Result<Snapshot> {
        let directory = fixture("merged");
        let target = serde_json::from_reader(File::open(directory.join("snapshot.json"))?)?;
        collect(target, |file, url| {
            read(file, url).unwrap_or_else(|| Ok(fs::read(directory.join(file))?))
        })
    }

    #[test]
    fn replays_both_fixtures() -> Result<()> {
        let snapshot = replay(fixture("merged"))?;
        assert!(snapshot.merged);
        assert_eq!(snapshot.pull_id, 2001);
        assert_eq!(snapshot.repository_id, 3001);
        assert_eq!(snapshot.author.map(|user| user.id), Some(1001));
        assert_eq!(snapshot.number, 17);
        assert_eq!(
            snapshot.merge_commit_sha.as_deref(),
            Some(snapshot.selected_sha.as_str())
        );
        assert_ne!(snapshot.head_sha, snapshot.selected_sha);
        assert_eq!(snapshot.check_runs[0].head_sha, snapshot.selected_sha);
        assert_eq!(snapshot.check_runs[0].id, 7001);
        assert_eq!(snapshot.issue_comments[0].id, 4001);
        assert_eq!(snapshot.reviews[0].id, 5001);
        assert_eq!(snapshot.inline_comments[0].id, 6001);
        assert_eq!(
            snapshot.inline_comments[0].pull_request_review_id,
            Some(5001)
        );
        assert!(replay(fixture("wrong-check-head"))
            .expect_err("different check SHA must be rejected")
            .to_string()
            .contains("head SHA does not match the selected commit"));
        Ok(())
    }

    #[test]
    fn accepts_leading_dot_repository_without_allowing_path_segments() -> Result<()> {
        let mut target = Target {
            repository: "example-org/.github".into(),
            number: 17,
            revision: Revision::Auto,
        };
        target.validate()?;
        target.repository = format!("{}/{}", "a".repeat(39), "b".repeat(100));
        target.validate()?;
        for repository in [
            "example-org/.",
            "example-org/..",
            "example-org/%2e%2e",
            "example-org/repo/extra",
        ] {
            target.repository = repository.into();
            assert!(target.validate().is_err(), "{repository}");
        }
        Ok(())
    }

    #[test]
    fn accepts_repository_named_repos() -> Result<()> {
        let target = Target {
            repository: "example-org/repos".into(),
            number: 17,
            revision: Revision::Merge,
        };
        let directory = fixture("merged");
        let snapshot = collect(target, |name, _| {
            let page = fs::read_to_string(directory.join(name))?;
            Ok(page
                .replace("example-org/example-repo", "example-org/repos")
                .into_bytes())
        })?;
        assert_eq!(snapshot.repository, "example-org/repos");
        assert_eq!(
            snapshot.issue_comments[0].issue_url,
            "/repos/example-org/repos/issues/17"
        );
        assert_eq!(
            snapshot.reviews[0].pull_request_url,
            "/repos/example-org/repos/pulls/17"
        );
        assert_eq!(
            snapshot.inline_comments[0].pull_request_url,
            "/repos/example-org/repos/pulls/17"
        );
        Ok(())
    }

    #[test]
    fn accepts_owner_named_repos() -> Result<()> {
        let target = Target {
            repository: "repos/example-repo".into(),
            number: 17,
            revision: Revision::Merge,
        };
        let directory = fixture("merged");
        let snapshot = collect(target, |name, _| {
            let page = fs::read_to_string(directory.join(name))?;
            Ok(page
                .replace("example-org/example-repo", "repos/example-repo")
                .into_bytes())
        })?;
        assert_eq!(snapshot.repository, "repos/example-repo");
        Ok(())
    }

    #[test]
    fn retains_user_and_enterprise_check_app_owners() -> Result<()> {
        let user_snapshot = replay(fixture("merged"))?;
        assert!(matches!(
            user_snapshot.check_runs[0]
                .app
                .as_ref()
                .and_then(|app| app.owner.as_ref()),
            Some(CheckAppOwner::User(Account { id: 1003, login }))
                if login == "example-automation"
        ));

        let enterprise_snapshot = merged_with(|name, _| {
            (name == "check-runs-1.json").then(|| {
                let file = File::open(fixture("merged").join(name))?;
                let mut page: Value = serde_json::from_reader(file)?;
                page["check_runs"][0]["app"]["owner"] =
                    serde_json::json!({"id": 9001, "slug": "example-enterprise"});
                Ok(serde_json::to_vec(&page)?)
            })
        })?;
        assert!(matches!(
            enterprise_snapshot.check_runs[0]
                .app
                .as_ref()
                .and_then(|app| app.owner.as_ref()),
            Some(CheckAppOwner::Enterprise { id: 9001, slug })
                if slug == "example-enterprise"
        ));
        Ok(())
    }

    #[test]
    fn retains_reviews_with_a_deleted_commit() -> Result<()> {
        let original = replay(fixture("merged"))?;
        assert_eq!(
            original.reviews[0].commit_id.as_deref(),
            Some(original.head_sha.as_str())
        );
        let deleted_commit = merged_with(|name, _| {
            (name == "reviews-1.json").then(|| {
                let file = File::open(fixture("merged").join(name))?;
                let mut page: Value = serde_json::from_reader(file)?;
                page[0]["commit_id"] = Value::Null;
                Ok(serde_json::to_vec(&page)?)
            })
        })?;
        assert_eq!(deleted_commit.reviews[0].id, 5001);
        assert_eq!(deleted_commit.reviews[0].commit_id, None);
        Ok(())
    }

    #[test]
    fn rejects_reviews_without_a_commit_id_property() {
        let error = merged_with(|name, _| {
            (name == "reviews-1.json").then(|| {
                let file = File::open(fixture("merged").join(name))?;
                let mut page: Value = serde_json::from_reader(file)?;
                page[0]
                    .as_object_mut()
                    .expect("review is an object")
                    .remove("commit_id");
                Ok(serde_json::to_vec(&page)?)
            })
        })
        .expect_err("a review must have a commit_id property");
        assert!(error.to_string().contains("missing field `commit_id`"));
    }

    #[test]
    fn requires_full_revision_shas_on_reviews_and_inline_comments() -> Result<()> {
        for (file, field, source) in [
            ("reviews-1.json", "commit_id", "review 5001"),
            ("inline-comments-1.json", "commit_id", "inline comment 6001"),
            (
                "inline-comments-1.json",
                "original_commit_id",
                "inline comment 6001",
            ),
        ] {
            let collect_with_sha = |sha: &str| {
                merged_with(|name, _| {
                    (name == file).then(|| {
                        let file = File::open(fixture("merged").join(name))?;
                        let mut page: Value = serde_json::from_reader(file)?;
                        page[0][field] = Value::String(sha.into());
                        Ok(serde_json::to_vec(&page)?)
                    })
                })
            };
            let error =
                collect_with_sha("1234567").expect_err("an abbreviated revision must be rejected");
            assert!(
                error
                    .to_string()
                    .contains(&format!("{source} {field} is not a full revision SHA")),
                "{error}"
            );
            collect_with_sha(&"a".repeat(64))?;
        }
        Ok(())
    }

    #[test]
    fn accepts_uppercase_review_commit_and_preserves_spelling() -> Result<()> {
        let sha = "1234567890ABCDEF1234567890ABCDEF12345678";
        let snapshot = merged_with(|name, _| {
            (name == "reviews-1.json").then(|| {
                let file = File::open(fixture("merged").join(name))?;
                let mut page: Value = serde_json::from_reader(file)?;
                page[0]["commit_id"] = Value::String(sha.into());
                Ok(serde_json::to_vec(&page)?)
            })
        })?;
        assert_eq!(snapshot.reviews[0].commit_id.as_deref(), Some(sha));
        Ok(())
    }

    #[test]
    fn accepts_uppercase_check_head_and_preserves_spelling() -> Result<()> {
        let sha = "ABCDEF1234567890ABCDEF1234567890ABCDEF12";
        let snapshot = merged_with(|name, _| {
            (name == "check-runs-1.json").then(|| {
                let file = File::open(fixture("merged").join(name))?;
                let mut page: Value = serde_json::from_reader(file)?;
                page["check_runs"][0]["head_sha"] = Value::String(sha.into());
                Ok(serde_json::to_vec(&page)?)
            })
        })?;
        assert_eq!(snapshot.selected_sha, sha.to_ascii_lowercase());
        assert_eq!(snapshot.check_runs[0].head_sha, sha);
        Ok(())
    }

    #[test]
    fn requires_check_suite_count_to_be_within_the_api_limit() -> Result<()> {
        for count in [1_000, 1_001] {
            let mut read_runs = false;
            let result = merged_with(|name, endpoint| {
                if name == "check-runs-1.json" {
                    read_runs = true;
                }
                matches!(name, "check-suites-1.json" | "check-suites-end.json").then(|| {
                    assert_eq!(
                        endpoint,
                        "repos/example-org/example-repo/commits/abcdef1234567890abcdef1234567890abcdef12/check-suites?per_page=1"
                    );
                    check_suites_with_count(count)
                })
            });
            if count == 1_000 {
                assert_eq!(result?.check_runs.len(), 1);
                assert!(read_runs);
            } else {
                let error = result.expect_err("the API omits runs from older suites");
                assert!(error.to_string().contains("cannot establish completeness"));
                assert!(error.to_string().contains("1001 check suites"));
                assert!(!read_runs);
            }
        }
        Ok(())
    }

    fn check_suites_with_count(count: usize) -> Result<Vec<u8>> {
        Ok(serde_json::to_vec(&serde_json::json!({
            "total_count": count,
            "check_suites": [{"id": 7101, "head_sha": "ABCDEF1234567890ABCDEF1234567890ABCDEF12"}]
        }))?)
    }

    #[test]
    fn rejects_check_suite_counts_that_change_during_collection() {
        for (after_count, reason) in [
            (1_001, "1001 check suites"),
            (999, "check suite count changed from 1000 to 999"),
        ] {
            let mut read_runs = false;
            let error = merged_with(|name, _| match name {
                "check-suites-1.json" => Some(check_suites_with_count(1_000)),
                "check-suites-end.json" => {
                    assert!(read_runs, "recount must occur after reading the check runs");
                    Some(check_suites_with_count(after_count))
                }
                "check-runs-1.json" => {
                    read_runs = true;
                    None
                }
                _ => None,
            })
            .expect_err("changed suite counts cannot establish completeness");
            assert!(error.to_string().contains("cannot establish completeness"));
            assert!(error.to_string().contains(reason), "{error}");
        }
    }

    #[test]
    fn rejects_malformed_or_wrong_revision_check_suite_rows() {
        let cases = [
            (
                serde_json::json!([{"id": 7101, "head_sha": "1234567890abcdef1234567890abcdef12345678"}]),
                "check suite head SHA does not match the selected commit",
            ),
            (
                serde_json::json!([{"id": 7101, "head_sha": "abcdef1"}]),
                "check suite head SHA is not a full revision SHA",
            ),
            (serde_json::json!(true), "expected a sequence"),
            (
                serde_json::json!([{"head_sha": "abcdef1234567890abcdef1234567890abcdef12"}]),
                "missing field `id`",
            ),
            (
                serde_json::json!([]),
                "has 0 check suite rows, expected 1 for total_count 1",
            ),
        ];
        for name_with_bad_page in ["check-suites-1.json", "check-suites-end.json"] {
            for (rows, reason) in &cases {
                let error = merged_with(|name, _| {
                    (name == name_with_bad_page).then(|| {
                        Ok(serde_json::to_vec(&serde_json::json!({
                            "total_count": 1,
                            "check_suites": rows
                        }))?)
                    })
                })
                .expect_err("invalid suite pages must not establish completeness");
                let message = error.to_string();
                assert!(
                    message.contains(name_with_bad_page) && message.contains(reason),
                    "{message}"
                );
            }
        }
    }

    #[test]
    fn rejects_surplus_check_suite_rows() {
        let suite =
            serde_json::json!({"id": 7101, "head_sha": "abcdef1234567890abcdef1234567890abcdef12"});
        for invalid_page in ["check-suites-1.json", "check-suites-end.json"] {
            for total in [0, 1] {
                let rows = vec![&suite; total + 1];
                let error = merged_with(|name, _| {
                    (name == invalid_page).then(|| {
                        Ok(serde_json::to_vec(&serde_json::json!({
                            "total_count": total,
                            "check_suites": rows
                        }))?)
                    })
                })
                .expect_err("the suite response must honor per_page=1 and total_count");
                assert_eq!(
                    error.to_string(),
                    format!(
                        "GitHub {invalid_page} has {} check suite rows, expected {total} for total_count {total}",
                        rows.len()
                    )
                );
            }
        }
    }

    #[test]
    fn zero_check_suites_require_zero_check_runs() -> Result<()> {
        for empty_runs in [false, true] {
            let result = merged_with(|name, _| match name {
                "check-suites-1.json" | "check-suites-end.json" => {
                    Some(Ok(br#"{"total_count":0,"check_suites":[]}"#.to_vec()))
                }
                "check-runs-1.json" if empty_runs => {
                    Some(Ok(br#"{"total_count":0,"check_runs":[]}"#.to_vec()))
                }
                _ => None,
            });
            if empty_runs {
                assert!(result?.check_runs.is_empty());
            } else {
                let error = result.expect_err("a check run must belong to a suite");
                assert!(error
                    .to_string()
                    .contains("found check runs but no check suites"));
            }
        }
        Ok(())
    }

    #[test]
    fn bounds_distinct_run_suite_ids_by_the_suite_total() -> Result<()> {
        for second_suite_id in [Some(7103), Some(7101), None] {
            let result = merged_with(|name, _| {
                if matches!(name, "check-suites-1.json" | "check-suites-end.json") {
                    return Some(check_suites_with_count(2));
                }
                (name == "check-runs-1.json").then(|| {
                    let file = File::open(fixture("merged").join(name))?;
                    let mut page: Value = serde_json::from_reader(file)?;
                    let first = page["check_runs"][0].clone();
                    let mut second = first.clone();
                    second["id"] = Value::from(7002);
                    second["check_suite"] = match second_suite_id {
                        Some(id) => serde_json::json!({"id": id}),
                        None => serde_json::json!({}),
                    };
                    let mut third = first.clone();
                    third["id"] = Value::from(7003);
                    third["check_suite"]["id"] = Value::from(7102);
                    page["total_count"] = Value::from(3);
                    page["check_runs"] = Value::Array(vec![first, second, third]);
                    Ok(serde_json::to_vec(&page)?)
                })
            });
            if second_suite_id == Some(7103) {
                let error = result.expect_err("three distinct suites cannot fit in a total of two");
                assert!(error.to_string().contains(
                    "responses identify 3 distinct check suites, but the selected commit has 2"
                ));
            } else {
                assert_eq!(result?.check_runs.len(), 3);
            }
        }
        Ok(())
    }

    #[test]
    fn bounds_the_union_of_suite_ids_from_both_reads_and_runs() -> Result<()> {
        for (closing_suite, run_suites, accepted) in [
            (7101, [7102, 7103], false),
            (7101, [7101, 7102], true),
            (7102, [7102, 7103], false),
            (7103, [7101, 7102], false),
        ] {
            let result = merged_with(|name, _| {
                matches!(
                    name,
                    "check-suites-1.json" | "check-suites-end.json" | "check-runs-1.json"
                )
                .then(|| {
                    let file = File::open(fixture("merged").join(name))?;
                    let mut page: Value = serde_json::from_reader(file)?;
                    page["total_count"] = Value::from(2);
                    if name == "check-runs-1.json" {
                        let mut first = page["check_runs"][0].clone();
                        let mut second = first.clone();
                        first["check_suite"]["id"] = Value::from(run_suites[0]);
                        second["id"] = Value::from(7002);
                        second["check_suite"]["id"] = Value::from(run_suites[1]);
                        page["check_runs"] = Value::Array(vec![first, second]);
                    } else if name == "check-suites-end.json" {
                        page["check_suites"][0]["id"] = Value::from(closing_suite);
                    }
                    Ok(serde_json::to_vec(&page)?)
                })
            });
            if accepted {
                assert_eq!(result?.check_runs.len(), 2);
            } else {
                let error = result.expect_err("three observed suites cannot fit in a total of two");
                assert!(error.to_string().contains(
                    "responses identify 3 distinct check suites, but the selected commit has 2"
                ));
            }
        }
        Ok(())
    }

    #[test]
    fn rejects_a_run_that_does_not_identify_the_sole_suite() {
        for suite in [serde_json::json!({"id": 7102}), serde_json::json!({})] {
            let error = merged_with(|name, _| {
                (name == "check-runs-1.json").then(|| {
                    let file = File::open(fixture("merged").join(name))?;
                    let mut page: Value = serde_json::from_reader(file)?;
                    page["check_runs"][0]["check_suite"] = suite.clone();
                    Ok(serde_json::to_vec(&page)?)
                })
            })
            .expect_err("each run must identify the sole suite");
            assert!(error
                .to_string()
                .contains("does not identify the sole check suite 7101"));
        }
    }

    #[test]
    fn rejects_a_change_in_the_sole_suite_id() {
        let error = merged_with(|name, _| {
            (name == "check-suites-end.json").then(|| {
                let file = File::open(fixture("merged").join(name))?;
                let mut page: Value = serde_json::from_reader(file)?;
                page["check_suites"][0]["id"] = Value::from(7102);
                Ok(serde_json::to_vec(&page)?)
            })
        })
        .expect_err("the sole suite identity must not change");
        assert!(error
            .to_string()
            .contains("sole check suite changed from 7101 to 7102"));
    }

    #[test]
    fn rejects_a_missing_check_suite_page() {
        let error = merged_with(|name, _| {
            (name == "check-suites-1.json")
                .then(|| Err(std::io::Error::from(std::io::ErrorKind::NotFound).into()))
        })
        .expect_err("a missing check-suite page must not be treated as empty");
        assert!(error
            .to_string()
            .contains("failed to fetch check-suites-1.json"));
    }

    #[test]
    fn pagination_stops_at_bound_and_rejects_truncation() -> Result<()> {
        let mut requests = Vec::new();
        let error = pages(
            &mut |_, url| {
                let first_id = (requests.len() * PAGE_SIZE) as u64;
                requests.push(url.to_owned());
                let ids: Vec<_> = (first_id..first_id + PAGE_SIZE as u64).collect();
                Ok(serde_json::to_vec(&ids)?)
            },
            "items",
            "items",
            |item| *item,
            |batch: Vec<u64>| Ok((batch, None)),
        )
        .expect_err("a full last page does not prove the collection ended");
        assert!(error.to_string().contains("10-page limit"));
        assert_eq!(requests.len(), MAX_PAGES);
        assert_eq!(requests[0], "items?per_page=100&page=1");
        assert_eq!(requests[MAX_PAGES - 1], "items?per_page=100&page=10");
        Ok(())
    }

    #[test]
    fn rejects_a_repeated_check_run_instead_of_counting_it_toward_total() -> Result<()> {
        let file = File::open(fixture("merged").join("check-runs-1.json"))?;
        let page: Value = serde_json::from_reader(file)?;
        let mut requests = Vec::new();
        let error = merged_with(|name, _| {
            let ids = match name {
                "check-runs-1.json" => 7001..7101,
                "check-runs-2.json" => 7100..7101,
                _ => return None,
            };
            requests.push(name.to_owned());
            let runs: Vec<_> = ids
                .map(|id| {
                    let mut run = page["check_runs"][0].clone();
                    run["id"] = Value::from(id);
                    run
                })
                .collect();
            Some(
                serde_json::to_vec(&serde_json::json!({
                    "total_count": 101,
                    "check_runs": runs
                }))
                .map_err(Into::into),
            )
        })
        .expect_err("101 rows do not make 101 distinct check runs");
        assert_eq!(requests, ["check-runs-1.json", "check-runs-2.json"]);
        assert!(error
            .to_string()
            .contains("check-runs returned duplicate source ID 7100"));
        Ok(())
    }

    #[test]
    fn missing_check_head_is_rejected() {
        let error = merged_with(|name, _| {
            (name == "check-runs-1.json").then(|| {
                let file = File::open(fixture("merged").join(name))?;
                let mut page: Value = serde_json::from_reader(file)?;
                page["check_runs"][0]
                    .as_object_mut()
                    .expect("check run is an object")
                    .remove("head_sha");
                Ok(serde_json::to_vec(&page)?)
            })
        })
        .expect_err("a check without a SHA must be rejected");
        assert!(error.to_string().contains("head_sha"));
    }

    #[test]
    fn fetch_error_is_distinct_from_empty_collection() -> Result<()> {
        let empty =
            merged_with(|name, _| (name == "issue-comments-1.json").then(|| Ok(b"[]".to_vec())))?;
        assert!(empty.issue_comments.is_empty());

        let error = merged_with(|name, _| {
            (name == "issue-comments-1.json").then(|| fail("test fetch failed"))
        })
        .expect_err("failed requests must not become empty collections");
        assert!(error
            .to_string()
            .contains("failed to fetch issue-comments-1.json"));
        Ok(())
    }

    #[test]
    fn rejects_comments_and_reviews_with_a_different_parent() {
        for (file, field, url, kind) in [
            (
                "issue-comments-1.json",
                "issue_url",
                "/repos/example-org/example-repo/issues/18",
                "issue comment",
            ),
            (
                "reviews-1.json",
                "pull_request_url",
                "/repos/example-org/another-repo/pulls/17",
                "review",
            ),
            (
                "inline-comments-1.json",
                "pull_request_url",
                "/repos/example-org/example-repo/pulls/17?other",
                "inline comment",
            ),
        ] {
            let error = merged_with(|name, _| {
                (name == file).then(|| {
                    let file = File::open(fixture("merged").join(name))?;
                    let mut page: Value = serde_json::from_reader(file)?;
                    page[0][field] = Value::String(url.into());
                    Ok(serde_json::to_vec(&page)?)
                })
            })
            .expect_err("foreign parents must be rejected");
            let error = error.to_string();
            assert!(
                error.contains(kind) && error.contains("belongs to a different parent"),
                "{error}"
            );
        }
    }

    fn merged_with_api_roots(root: impl Fn(&str) -> &'static str) -> Result<Snapshot> {
        let directory = fixture("merged");
        merged_with(|name, _| {
            Some(
                fs::read_to_string(directory.join(name))
                    .map(|page| {
                        page.replace("\"/repos/", &format!("\"{}/repos/", root(name)))
                            .into_bytes()
                    })
                    .map_err(Into::into),
            )
        })
    }

    #[test]
    fn rejects_changed_api_path_prefix_case() {
        for (file, reason) in [
            ("issue-comments-1.json", "belongs to a different parent"),
            ("pull-end.json", "pull identity changed during collection"),
        ] {
            let error = merged_with_api_roots(|name| {
                if name == file {
                    "https://192.0.2.1/API/v3"
                } else {
                    "https://192.0.2.1/api/v3"
                }
            })
            .expect_err("API path comparison must be case-sensitive");
            assert!(error.to_string().contains(reason), "{error}");
        }
    }

    #[test]
    fn accepts_explicit_default_port_and_origin_case_variations() -> Result<()> {
        for (implicit, explicit) in [
            (
                "https://[2001:db8::1]/api/v3",
                "HTTPS://[2001:DB8::1]:443/api/v3",
            ),
            (
                "http://[2001:db8::1]/api/v3",
                "HTTP://[2001:DB8::1]:80/api/v3",
            ),
        ] {
            let snapshot = merged_with_api_roots(|name| {
                if name == "pull-start.json" {
                    implicit
                } else {
                    explicit
                }
            })?;
            assert_eq!(snapshot.pull_id, 2001);
        }
        Ok(())
    }

    #[test]
    fn accepts_equivalent_ipv6_origin_spellings() -> Result<()> {
        let snapshot = merged_with_api_roots(|name| {
            if name == "pull-start.json" {
                "https://[2001:db8::1]/api/v3"
            } else {
                "https://[2001:0db8:0000:0000:0000:0000:0000:0001]/api/v3"
            }
        })?;
        assert_eq!(snapshot.pull_id, 2001);
        Ok(())
    }

    #[test]
    fn checks_use_selected_commit_and_a_moving_head_is_rejected() {
        let mut checked_commit = false;
        let error = merged_with(|name, endpoint| {
            if name == "check-runs-1.json" {
                assert_eq!(
                    endpoint,
                    "repos/example-org/example-repo/commits/abcdef1234567890abcdef1234567890abcdef12/check-runs?filter=all&per_page=100&page=1"
                );
                checked_commit = true;
            }
            (name == "pull-end.json").then(|| {
                let file = File::open(fixture("merged").join(name))?;
                let mut pull: Value = serde_json::from_reader(file)?;
                pull["head"]["sha"] = Value::String("9".repeat(40));
                Ok(serde_json::to_vec(&pull)?)
            })
        })
        .expect_err("a moving head must be rejected even when collecting merge checks");
        assert!(checked_commit);
        assert!(error
            .to_string()
            .contains("pull head changed during collection"));
    }

    #[test]
    fn rejects_missing_merge_sha_in_either_read_even_when_selecting_head() -> Result<()> {
        let directory = fixture("merged");
        for invalid_page in ["pull-start.json", "pull-end.json"] {
            for omit_field in [false, true] {
                let mut target: Target =
                    serde_json::from_reader(File::open(directory.join("snapshot.json"))?)?;
                target.revision = Revision::Head;
                let error = collect(target, |name, _| {
                    let path = directory.join(name);
                    if !matches!(name, "pull-start.json" | "pull-end.json") {
                        return Ok(fs::read(path)?);
                    }
                    let mut pull: Value = serde_json::from_reader(File::open(path)?)?;
                    pull["head"]["sha"] = pull["merge_commit_sha"].clone();
                    if name == invalid_page {
                        if omit_field {
                            pull.as_object_mut()
                                .expect("pull response is an object")
                                .remove("merge_commit_sha");
                        } else {
                            pull["merge_commit_sha"] = Value::Null;
                        }
                    }
                    Ok(serde_json::to_vec(&pull)?)
                })
                .expect_err("each merged PR response must identify a merge commit");
                assert_eq!(
                    error.to_string(),
                    "merged GitHub pull has no merge commit SHA"
                );
            }
        }
        Ok(())
    }

    #[test]
    fn accepts_case_only_changes_to_pull_revisions() -> Result<()> {
        let head = "1234567890ABCDEF1234567890ABCDEF12345678";
        let merge = "ABCDEF1234567890ABCDEF1234567890ABCDEF12";
        let snapshot = merged_with(|name, endpoint| {
            if name == "check-runs-1.json" {
                assert!(endpoint.contains(&format!(
                    "/commits/{}/check-runs?",
                    merge.to_ascii_lowercase()
                )));
            }
            (name == "pull-start.json").then(|| {
                let file = File::open(fixture("merged").join(name))?;
                let mut pull: Value = serde_json::from_reader(file)?;
                pull["head"]["sha"] = Value::String(head.into());
                pull["merge_commit_sha"] = Value::String(merge.into());
                Ok(serde_json::to_vec(&pull)?)
            })
        })?;
        assert_eq!(snapshot.head_sha, head);
        assert_eq!(snapshot.selected_sha, merge);
        assert_eq!(snapshot.merge_commit_sha.as_deref(), Some(merge));
        Ok(())
    }
}
