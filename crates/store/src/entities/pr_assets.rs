//! The screenshots a posted review carries — DEV-1554, S25.
//!
//! **The evidence page is private; the review is not.** A screenshot reaches the author only
//! if it is in the GitHub review itself, so a posted finding that cites a screenshot carries
//! it, as an image linked raw from the repository's `pr-assets` branch — where every Deverge
//! pull request's images already live (`docs/evidence-runs.md`, "Where a posted screenshot
//! lives"). Never the run's page as the image's source: that page is private, and an image
//! from it renders for nobody but its owner.
//!
//! **The address is known before anything is committed**, which is what lets it be part of
//! what the developer signs off: `pr-assets/<folder>/E-<id>-<slug>.png` is decided by the
//! review, the item, its caption and the repository's folder style (`pr-<n>` or the ticket
//! key, `repo pr-assets`), and composing it into the body changes nothing on
//! GitHub. The commit happens at post, and only there (`review-desk post`).
//!
//! **A screenshot is attached only when its item passes the secret check and its file is
//! there.** The item is the record the run kept about the picture — caption, what it showed,
//! the element it was cut to — and the same check `evidence put` runs on the document runs
//! on it; a file no longer on this machine cannot be committed. Either way the screenshot is
//! left out of the body and named, never posted as a broken or a leaking image.
//!
//! **A repository may take no images at all** (`repo pr-assets --folder link`): a client's,
//! say, where a branch of screenshots is not ours to add. Its findings carry a link to the
//! item on the run's page instead, and nothing is committed. The page stays as private as its
//! owner keeps it, so sharing it with the pull request's author is the developer's to do. A run
//! with no page has nothing to link, and the Draft's check says so rather than dropping it.

use std::collections::BTreeMap;
use std::path::PathBuf;

use rusqlite::{params, Connection, OptionalExtension};
use serde::Serialize;
use serde_json::Value;

use crate::entities::evidence_run::{changed_files, evidence_dir, plain_file};
use crate::error::{Result, StoreError, GIVE_THE_TICKET};
use crate::evidence::find_secrets;
use crate::Store;

/// The branch every image is committed to.
pub const PR_ASSETS_BRANCH: &str = "pr-assets";

/// One cited screenshot of a posted finding, and where it goes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PostedShot {
    pub finding_seq: i64,
    /// `E-12`.
    pub id: String,
    /// The run that took it, and the commit that run was at.
    pub run: i64,
    pub head_sha: String,
    pub caption: String,
    /// The item's file, relative to the run's directory: what the dashboard previews.
    pub file: String,
    /// The run's folder on this machine, which `file` has to be in: see [`PostedShot::read`].
    #[serde(skip)]
    pub folder: PathBuf,
    /// Whether `file` leads out of that folder, by its path or by a link. Such a review is not
    /// posted at all: whoever recorded the run named something that is not its picture.
    #[serde(skip)]
    pub leads_out: bool,
    /// `pr-62/E-12-empty-definition-export.png`, under the `pr-assets` branch.
    pub asset_path: String,
    /// `https://raw.githubusercontent.com/<repo>/pr-assets/<asset_path>`.
    pub raw_url: String,
    /// The item on the run's page, `<artifact_url>#E-12`, when the repository takes links and
    /// not images. The review then links this, and nothing is committed.
    pub page_url: Option<String>,
    /// Why it is not attached: a credential in its item, no file to commit, or no page to
    /// link. `None` when attached.
    pub refused: Option<String>,
    /// Whether the file may show a later run: it may have been written over since the run was
    /// recorded. `None` when that cannot be told. It is attached all the same, and the Draft
    /// says so before it is signed off.
    pub may_have_changed: Option<bool>,
}

impl PostedShot {
    pub fn attached(&self) -> bool {
        self.refused.is_none()
    }

    /// The picture, **checked at the moment it is read**: only a plain file inside the run's
    /// folder, links followed, as the page serves it.
    pub fn read(&self) -> std::io::Result<Vec<u8>> {
        let there = plain_file(&self.folder, &self.file)?.ok_or_else(|| {
            let why = "it is not a plain file inside the run's folder";
            std::io::Error::new(std::io::ErrorKind::NotFound, why)
        })?;
        std::fs::read(there)
    }

    /// The two lines a finding carries for it, under its text: the image, then its caption
    /// in small type — the id and the run, as S25 draws it.
    ///
    /// The same with a link in the image's place when the repository takes no images.
    pub fn markdown(&self) -> String {
        let (mark, url) = match &self.page_url {
            Some(page) => ("", page),
            None => ("!", &self.raw_url),
        };
        format!(
            "{mark}[{id} · {caption}]({url})\n<sub>{id} · run {run} at {sha}</sub>",
            id = self.id,
            caption = self.caption.replace(['[', ']'], ""),
            run = self.run,
            sha = short(&self.head_sha),
        )
    }
}

/// Which folder of `pr-assets` a repository's review screenshots go in, or that none do.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PrAssetsFolder {
    /// `pr-<n>/`, as `devergehq/fini` does. The default.
    Pr,
    /// The review's ticket key, `BAKE-41/`, as `bakery/storefront` does.
    Ticket,
    /// None: the repository takes no images, and a finding links the run's page instead.
    Link,
}

impl PrAssetsFolder {
    pub fn as_str(self) -> &'static str {
        match self {
            PrAssetsFolder::Pr => "pr",
            PrAssetsFolder::Ticket => "ticket",
            PrAssetsFolder::Link => "link",
        }
    }

    pub fn parse(value: &str) -> Result<Self> {
        match value {
            "pr" => Ok(PrAssetsFolder::Pr),
            "ticket" => Ok(PrAssetsFolder::Ticket),
            "link" => Ok(PrAssetsFolder::Link),
            other => Err(StoreError::InvalidValue {
                field: "pr_assets_folder",
                value: other.to_string(),
                expected: "pr (pr-<n>/, the default), ticket (the review's ticket key) or link \
                           (no images: a link to the evidence page)"
                    .to_string(),
            }),
        }
    }
}

impl Store {
    /// The folder style `repo` files its review screenshots under; `pr` unless set.
    pub fn pr_assets_folder(&self, repo: &str) -> Result<PrAssetsFolder> {
        folder_style(&self.conn, repo)
    }

    /// Set it. **A draft already composed keeps the addresses it was composed with** until
    /// it is written again; one already signed off then no longer matches, and `post`
    /// refuses it rather than posting an address the developer did not read.
    pub fn set_pr_assets_folder(
        &self,
        repo: &str,
        folder: PrAssetsFolder,
    ) -> Result<PrAssetsFolder> {
        if !crate::normalise::is_repo_name(repo) {
            return Err(StoreError::InvalidValue {
                field: "repo",
                value: repo.to_string(),
                expected: "owner/name".to_string(),
            });
        }
        self.conn.execute(
            "INSERT INTO repository_settings (repo, pr_assets_folder, updated_at)
             VALUES (?1, ?2, ?3)
             ON CONFLICT (repo) DO UPDATE SET
                 pr_assets_folder = excluded.pr_assets_folder,
                 updated_at       = excluded.updated_at",
            params![crate::normalise::repo(repo), folder.as_str(), self.now()],
        )?;
        Ok(folder)
    }

    /// Every cited screenshot of the review's findings, attached or refused, finding by
    /// finding in the order each cites them. The Draft's check and `post` both read it.
    pub fn posted_shots(&self, review_id: i64) -> Result<Vec<PostedShot>> {
        Ok(shots_by_finding(&self.conn, review_id)?
            .into_values()
            .flatten()
            .collect())
    }
}

/// The same, by finding. Empty when the review has no evidence run.
pub(crate) fn shots_by_finding(
    conn: &Connection,
    review_id: i64,
) -> Result<BTreeMap<i64, Vec<PostedShot>>> {
    let Some((document, stored, row_head, page, put_at)) = conn
        .query_row(
            "SELECT document, dir, head_sha, artifact_url, put_at FROM evidence_runs
             WHERE review_id = ?1 ORDER BY run_n DESC LIMIT 1",
            params![review_id],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, Option<String>>(3)?,
                    row.get::<_, i64>(4)?,
                ))
            },
        )
        .optional()?
    else {
        return Ok(BTreeMap::new());
    };
    let dir = evidence_dir(conn, &stored);
    let (repo, pr, ticket): (String, i64, Option<String>) = conn.query_row(
        "SELECT repo, pr, ticket_id FROM reviews WHERE id = ?1",
        params![review_id],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    )?;
    // Decided once the review is known to carry a screenshot: a `ticket` repository's review
    // with no ticket is refused only when there is an image to file.
    let style = folder_style(conn, &repo)?;
    // Checked against the schema when it was put; a document that no longer reads carries
    // no screenshot rather than refusing to compose the draft at all.
    let Ok(document) = serde_json::from_str::<Value>(&document) else {
        return Ok(BTreeMap::new());
    };

    let items: BTreeMap<&str, &Value> = document["evidence"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|item| item["kind"] == "screenshot")
        .filter_map(|item| Some((item["id"].as_str()?, item)))
        .collect();
    let heads: BTreeMap<i64, &str> = document["runs"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|run| Some((run["n"].as_i64()?, run["head_sha"].as_str()?)))
        .collect();

    let mut cited = conn.prepare(
        "SELECT finding_seq, evidence_id FROM finding_evidence_ids
         WHERE review_id = ?1 ORDER BY finding_seq, position",
    )?;
    let mut shots = BTreeMap::<i64, Vec<PostedShot>>::new();
    for row in cited.query_map(params![review_id], |row| {
        Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
    })? {
        let (seq, id) = row?;
        let Some(item) = items.get(id.as_str()) else {
            continue;
        };
        let Some(file) = item["file"].as_str() else {
            continue;
        };
        let folder = folder(style, pr, ticket.as_deref(), &repo)?;
        let run = item["run"].as_i64().unwrap_or(1);
        let caption = item["caption"].as_str().unwrap_or(&id).to_string();
        let asset_path = format!("{folder}/{id}-{}.png", slug(&caption));
        // Found as the page finds it, so that what is posted is what the draft shows.
        let found = matches!(plain_file(&dir, file), Ok(Some(_)));
        let leads_out = !found && style != PrAssetsFolder::Link && dir.join(file).exists();
        let page_url = match style {
            PrAssetsFolder::Link => page.as_deref().map(|page| item_on_page(page, &id)),
            PrAssetsFolder::Pr | PrAssetsFolder::Ticket => None,
        };
        shots.entry(seq).or_default().push(PostedShot {
            finding_seq: seq,
            raw_url: format!(
                "https://raw.githubusercontent.com/{repo}/{PR_ASSETS_BRANCH}/{asset_path}"
            ),
            refused: refusal(style, item, (found, leads_out), page_url.as_deref()),
            page_url,
            id,
            run,
            head_sha: heads.get(&run).copied().unwrap_or(&row_head).to_string(),
            caption,
            may_have_changed: {
                let told = changed_files(conn, &stored, put_at, &[file.to_string()]);
                told.unknown.is_empty().then_some(!told.changed.is_empty())
            },
            file: file.to_string(),
            leads_out,
            folder: dir.clone(),
            asset_path,
        });
    }
    Ok(shots)
}

/// Where one item is on the run's page: `<page>#E-12`, which opens it there. A `(` or `)` in
/// the address would end the markdown link early, so it is escaped.
fn item_on_page(page: &str, id: &str) -> String {
    let page = page.split('#').next().unwrap_or(page);
    format!("{}#{id}", page.replace('(', "%28").replace(')', "%29"))
}

/// Why a screenshot cannot be attached, or `None`. The secret check comes first in every
/// style: a link carries the caption too.
fn refusal(
    style: PrAssetsFolder,
    item: &Value,
    (found, leads_out): (bool, bool),
    page_url: Option<&str>,
) -> Option<String> {
    if let Some(found) = find_secrets(item).first() {
        let at = found.at.trim_start_matches('$').trim_start_matches('.');
        return Some(format!(
            "{} at {}",
            found.what,
            if at.is_empty() { "the item" } else { at }
        ));
    }
    // A link needs the page, and not this machine's copy of the file.
    if style == PrAssetsFolder::Link {
        return page_url.is_none().then(|| {
            "this repository takes links and not images, and the run has no page to link \
             (`evidence put --artifact`)"
                .to_string()
        });
    }
    if leads_out {
        return Some("it does not name a file in the run's folder".to_string());
    }
    if !found {
        return Some("file no longer on this machine".to_string());
    }
    None
}

/// Read under the name the record keys every repository on, whatever case it was typed in: a
/// setting saved as `Acme/Portal` and looked up as `acme/portal` would do nothing and not say so.
fn folder_style(conn: &Connection, repo: &str) -> Result<PrAssetsFolder> {
    let held: Option<String> = conn
        .query_row(
            "SELECT pr_assets_folder FROM repository_settings WHERE repo = ?1",
            params![crate::normalise::repo(repo)],
            |row| row.get(0),
        )
        .optional()?;
    held.map_or(Ok(PrAssetsFolder::Pr), |value| {
        PrAssetsFolder::parse(&value)
    })
}

/// The folder a review's images go in, in the style its repository uses: `pr-<n>`, or the
/// review's ticket key.
///
/// **A `ticket` repository's review with no ticket is refused, never filed under `pr-<n>`.**
/// The body would link a folder nobody in that repository looks in, and the developer would
/// have signed off an address that is not the repository's. The way out is to link the
/// ticket (`review open --ticket` on the same head) or set the repository back to `pr`.
fn folder(style: PrAssetsFolder, pr: i64, ticket: Option<&str>, repo: &str) -> Result<String> {
    match style {
        // `link` files nothing; the path is only what it would have been.
        PrAssetsFolder::Pr | PrAssetsFolder::Link => Ok(format!("pr-{pr}")),
        PrAssetsFolder::Ticket => {
            let key: String = ticket
                .unwrap_or_default()
                .rsplit('/')
                .next()
                .unwrap_or_default()
                .chars()
                .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
                .collect();
            if key.is_empty() {
                return Err(StoreError::InvalidValue {
                    field: "ticket_id",
                    value: String::new(),
                    expected: format!(
                        "a ticket key on this review: {repo} files review screenshots under \
                         pr-assets/<ticket>/, and this review cites a screenshot but has no \
                         ticket. {GIVE_THE_TICKET} on the same head, or set the repository \
                         back with `repo pr-assets --repo {repo} --folder pr`"
                    ),
                });
            }
            Ok(key)
        }
    }
}

/// A caption as a file name: lowercase words joined by `-`, at most 48 characters.
pub(crate) fn slug(caption: &str) -> String {
    let mut out = String::new();
    for word in caption
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|word| !word.is_empty())
    {
        if out.len() + word.len() + 1 > 48 {
            break;
        }
        if !out.is_empty() {
            out.push('-');
        }
        out.push_str(&word.to_ascii_lowercase());
    }
    if out.is_empty() {
        "screenshot".to_string()
    } else {
        out
    }
}

fn short(sha: &str) -> &str {
    sha.get(..7).unwrap_or(sha)
}

#[cfg(test)]
mod tests {
    use super::slug;

    #[test]
    fn a_caption_becomes_a_file_name() {
        assert_eq!(
            slug("Reload after the withdraw"),
            "reload-after-the-withdraw"
        );
        assert_eq!(slug("Sidebar \"Clients\""), "sidebar-clients");
        assert_eq!(slug("«»"), "screenshot");
        assert!(slug(&"word ".repeat(40)).len() <= 48);
    }
}
