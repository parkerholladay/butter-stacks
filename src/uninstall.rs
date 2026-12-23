use std::{env, fs, path::Path};

use crate::{
    CliResult, Diagnostic, Invocation, failure,
    upgrade::{INSTALLED, ownership::Installation},
    warning,
};

mod settings;
#[cfg(test)]
mod tests;

pub(super) fn run(args: &[String], invocation: &mut Invocation) -> CliResult<()> {
    let assume_yes = match args {
        [] => false,
        [flag] if flag == "--yes" => true,
        _ => return Err(Diagnostic::usage("bs uninstall [--yes]")),
    };
    let binary = env::current_exe().map_err(|e| failure("cannot locate running bs").detail(e))?;
    let install = Installation::inspect_for_uninstall(binary)?;
    let settings = settings::Plan::inspect(&install.binary)?;
    eprintln!("Uninstall Butter Stacks {INSTALLED}");
    settings.describe(invocation);
    eprintln!("Remove binary: {}", install.binary.display());
    eprintln!("Remove receipt: {}", install.receipt.display());
    eprintln!(
        "Keep directories, including {}",
        install.binary.parent().unwrap().display()
    );
    #[cfg(windows)]
    eprintln!("If Windows locks the moved executable, remove it manually after bs exits.");

    if !assume_yes {
        if !invocation.is_interactive() {
            return Err(warning("confirmation requires an interactive terminal")
                .text("; nothing changed; to confirm without prompting run ")
                .command("bs uninstall --yes"));
        }
        let result = invocation.text("Uninstall Butter Stacks? [y/N]").prompt();
        let answer = crate::terminal::handle_prompt(result, "Uninstall", |e| {
            failure("cannot read confirmation")
                .detail(e)
                .text("; nothing changed; retry in a terminal")
        })?;
        if !is_affirmative(&answer) {
            eprintln!("Uninstall declined; nothing changed.");
            return Ok(());
        }
    }

    install
        .revalidate()
        .map_err(|error| error.text("; nothing changed; verify the installation and retry"))?;
    settings
        .apply(invocation)
        .map_err(|error| error.text("; binary and receipt not removed"))?;
    remove_installation(&install, invocation)
}

fn is_affirmative(answer: &str) -> bool {
    let answer = answer.trim();
    answer.eq_ignore_ascii_case("y") || answer.eq_ignore_ascii_case("yes")
}

fn remove_installation(install: &Installation, invocation: &mut Invocation) -> CliResult<()> {
    install.revalidate().map_err(|error| {
        error.text("; binary and receipt not removed; verify the installation and retry")
    })?;
    remove_binary(&install.binary, invocation).map_err(|error| {
        error.text("; binary and receipt not removed; check permissions and close other bs processes, then retry ")
            .command("bs uninstall")
    })?;
    invocation.completed(format!("removed {}", install.binary.display()));
    remove_receipt(install)?;
    invocation.completed(format!("removed {}", install.receipt.display()));
    Ok(())
}

fn remove_receipt(install: &Installation) -> CliResult<()> {
    let path = &install.receipt;
    install.revalidate_receipt().map_err(|error| {
        error.text(format!(
            "; binary removed; inspect {} manually and remove only the original installer receipt",
            path.display()
        ))
    })?;
    fs::remove_file(path).map_err(|e| {
        failure("cannot remove receipt").detail(e).text(format!(
            "; binary removed; check permissions and manually remove {}",
            path.display()
        ))
    })
}

#[cfg(unix)]
fn remove_binary(path: &Path, _: &Invocation) -> CliResult<()> {
    fs::remove_file(path).map_err(|e| failure("cannot remove bs").detail(e))
}

#[cfg(windows)]
fn remove_binary(path: &Path, invocation: &Invocation) -> CliResult<()> {
    let stage =
        crate::upgrade::windows::create_private_stage(path.parent().unwrap(), ".bs-uninstall-")
            .map_err(|e| failure("cannot stage uninstall").detail(e))?
            .keep();
    if let Some(note) = move_and_clean(path, &stage)? {
        eprintln!("{}", note.report(invocation.stderr()));
    }
    Ok(())
}

#[cfg(any(windows, test))]
fn move_and_clean(binary: &Path, stage: &Path) -> CliResult<Option<Diagnostic>> {
    let moved = stage.join("previous.exe");
    if let Err(e) = fs::rename(binary, &moved) {
        let mut error = failure("cannot move bs").detail(e);
        if let Err(e) = fs::remove_dir(stage) {
            error = error.text(format!("; remove {} when empty ({e})", stage.display()));
        }
        return Err(error);
    }
    Ok(clean_stage(&moved, stage))
}

#[cfg(any(windows, test))]
fn clean_stage(moved: &Path, stage: &Path) -> Option<Diagnostic> {
    if let Err(e) = fs::remove_file(moved) {
        return Some(
            warning("could not delete moved executable")
                .detail(e)
                .text(format!(
                    "; after bs exits, remove {} and then {} when empty",
                    moved.display(),
                    stage.display()
                )),
        );
    }
    fs::remove_dir(stage).err().map(|e| {
        warning("could not remove staging directory")
            .detail(e)
            .text(format!("; remove {} when empty", stage.display()))
    })
}
