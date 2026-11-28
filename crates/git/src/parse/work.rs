#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkCommit {
    pub subject: String,
    pub files: Vec<String>,
}

pub fn parse_work_log(out: &str) -> Vec<WorkCommit> {
    out.split('\u{1e}')
        .filter(|r| !r.is_empty())
        .map(|r| {
            let mut lines = r.lines();
            let subject = lines.next().unwrap_or_default().trim().to_owned();
            let files = lines.filter(|l| !l.is_empty()).map(str::to_owned).collect();
            WorkCommit { subject, files }
        })
        .collect()
}

pub fn parse_merge_parents(out: &str) -> Vec<Vec<String>> {
    out.lines()
        .map(|l| {
            l.split(' ')
                .filter(|w| !w.is_empty())
                .map(str::to_owned)
                .collect()
        })
        .filter(|v: &Vec<String>| !v.is_empty())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse::fixture;

    fn captured(name: &str) -> String {
        String::from_utf8(fixture(name)).unwrap()
    }

    #[test]
    fn parses_the_captured_log_of_a_merged_branch() {
        let got = parse_work_log(&captured("skills/log-subjects-name-only.txt"));
        let subjects: Vec<&str> = got.iter().map(|c| c.subject.as_str()).collect();
        assert_eq!(
            subjects,
            [
                "Add the deploy script",
                "Wire deploy into CI",
                "Drop the notes"
            ]
        );
        assert_eq!(got[0].files, ["deploy/run.sh"]);
        assert_eq!(got[1].files, ["ci.yml", "my notes.md"]);
        assert!(parse_work_log("").is_empty());
    }

    #[test]
    fn parses_the_captured_merge_parents() {
        let got = parse_merge_parents(&captured("skills/rev-list-merges-parents.txt"));
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].len(), 3, "merge, first parent, branch tip");
        assert!(got[0].iter().all(|id| id.len() == 40));
        assert!(parse_merge_parents("\n \n").is_empty());
    }
}
