//! Export text incrementally, independently of the UI's search and loaded pages.
use super::*;

fn text(value: &str) -> String {
    value
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect()
}

impl ModStore {
    pub fn export_list(&self, target: &Path) -> Result<usize, String> {
        let _lock = self.instances.lock_mutations().map_err(|e| e.to_string())?;
        let names = self.names()?;
        let parent = target.parent().ok_or("Invalid export destination")?;
        let mut output = tempfile::NamedTempFile::new_in(parent).map_err(|e| e.to_string())?;
        writeln!(
            output,
            "Mods: {}\nFiles: {}\n\nName\tVersion\tAuthors\tFile\tStatus\tHomepage",
            text(&self.name),
            names.len()
        )
        .map_err(|e| e.to_string())?;
        for name in &names {
            let entry = self.entry(name)?;
            writeln!(
                output,
                "{}\t{}\t{}\t{}\t{}\t{}",
                text(&entry.name),
                text(&entry.version),
                text(&entry.authors),
                text(&entry.file_name),
                if entry.enabled { "Enabled" } else { "Disabled" },
                text(entry.homepage.as_deref().unwrap_or(""))
            )
            .map_err(|e| e.to_string())?;
        }
        output.persist_noclobber(target).map_err(|_| {
            "Destination already exists or the mod list could not be exported".to_owned()
        })?;
        Ok(names.len())
    }
}
