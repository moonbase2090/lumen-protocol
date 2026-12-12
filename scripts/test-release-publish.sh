#!/usr/bin/env bash
# Structure checks on .github/workflows/release-check.yml: the signing, notarizing
# and publishing path cannot be weakened without one of these failing. They read
# the workflow only; nothing is run or published.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
exec ruby -ryaml - "$ROOT/.github/workflows/release-check.yml" <<'RUBY'
w = YAML.safe_load(File.read(ARGV[0]), aliases: false)
jobs = w.fetch("jobs")
steps = ->(j) { jobs.fetch(j).fetch("steps", []) }
runs = ->(j) { steps.(j).map { |s| s["run"].to_s }.join("\n") }
failed = false
check = lambda do |desc, ok|
  puts "#{ok ? 'ok  ' : 'FAIL'} #{desc}"
  failed ||= !ok
end

check.("the workflow default permission is contents: read", w["permissions"] == { "contents" => "read" })
publishers = %w[attach-release publish-preview publish-stable]
check.("only the publish and attach jobs have write access",
       jobs.select { |_, v| v.dig("permissions", "contents") == "write" }.keys.sort == publishers)
# id-token: write lets a job sign in to Azure over OIDC for Windows code
# signing; it grants no write access to the repository.
check.("no job asks for any other write permission",
       jobs.all? { |name, j| j.fetch("permissions", {}).all? { |k, v| k == "contents" || v != "write" || (k == "id-token" && name == "windows-package") } })
check.("only windows-package can sign in to Azure",
       jobs.select { |_, v| v.dig("permissions", "id-token") == "write" }.keys == ["windows-package"])
check.("publish-preview waits for the release gate and the signed build",
       jobs["publish-preview"]["needs"].sort == %w[macos-signed release-check])
cond = jobs["publish-preview"]["if"].to_s
check.("publish-preview runs only for a pushed preview tag",
       cond.include?("refs/tags/v") && cond.include?("-preview.") && cond.include?("github.event_name == 'push'"))
pub = runs.("publish-preview")
check.("the release is a prerelease and needs an existing tag",
       pub.include?("gh release create") && pub.include?("--prerelease") && pub.include?("--verify-tag"))
check.("nothing creates or pushes a tag or publishes a crate",
       jobs.keys.none? { |j| ["git tag", "git push", "--target", "cargo publish"].any? { |x| runs.(j).include?(x) } })
check.("the preview release text is checked before publishing",
       pub.index("check-public-text.sh") && pub.index("gh release create") &&
       pub.index("check-public-text.sh") < pub.index("gh release create"))
check.("publish-stable waits for the release gate and the signed build",
       jobs["publish-stable"]["needs"].sort == %w[macos-signed release-check])
stable_cond = jobs["publish-stable"]["if"].to_s
check.("publish-stable runs only for a pushed tag without a suffix",
       stable_cond.include?("refs/tags/v") && stable_cond.include?("!contains(github.ref_name, '-')") &&
       stable_cond.include?("github.event_name == 'push'"))
check.("a tag cannot start both the preview and the stable publish",
       cond.include?("contains(github.ref_name, '-preview.')") && stable_cond.include?("!contains(github.ref_name, '-')"))
stable = runs.("publish-stable")
check.("the stable release is a full release marked latest, never a prerelease, and needs an existing tag",
       stable.include?("gh release create") && stable.include?("--latest") && stable.include?("--verify-tag") &&
       !stable.include?("--prerelease"))
check.("the stable tag must be a plain version and name the package version",
       stable.include?("^v[0-9]+") && stable.include?("does not match the package version"))
check.("the stable release text is checked before publishing",
       stable.index("check-public-text.sh") && stable.index("check-public-text.sh") < stable.index("gh release create"))
attach = runs.("attach-release")
attach_cond = jobs["attach-release"]["if"].to_s
check.("attach-release is a manual run with a tag and a run id and never a tag push",
       attach_cond.include?("workflow_dispatch") && attach_cond.include?("inputs.tag") && attach_cond.include?("inputs.run_id") &&
       !attach_cond.include?("push"))
check.("attach-release takes a stable tag and a numeric run id, of a draft-free full release",
       attach.include?("^v[0-9]+") && attach.include?("^[0-9]+$") && attach.include?("isDraft") && attach.include?("isPrerelease"))
check.("attach-release takes files only from a successful Release check on main or the tag",
       attach.include?("Release check") && attach.include?("success") && attach.include?("headBranch"))
check.("attach-release takes only a run at the tag's commit or after it",
       attach.include?("headSha") && attach.include?("compare/") && attach.include?("identical | ahead) ;;") && !attach.include?("behind"))
check.("two attach runs cannot overlap and rewrite SHA256SUMS at once",
       jobs["attach-release"].dig("concurrency", "group") == "attach-release" &&
       jobs["attach-release"].dig("concurrency", "cancel-in-progress") == false)
check.("attach-release writes SHA256SUMS with the script that lists the files itself",
       attach.include?("scripts/write-release-sums.sh") && !attach.include?("Bright-* bright-*"))
check.("attach-release checks the files and the text before it uploads, and uploads with --clobber",
       attach.index("verify-attach-files.sh") && attach.index("check-public-text.sh") && attach.index("gh release upload") &&
       attach.index("verify-attach-files.sh") < attach.index("gh release upload") &&
       attach.index("check-public-text.sh") < attach.index("gh release upload") && attach.include?("--clobber"))
check.("attach-release writes SHA256SUMS over every file again",
       attach.include?("write-release-sums.sh") && attach.include?("SHA256SUMS") && attach.include?("gh release download"))
check.("a manual attach run does not rebuild the release",
       %w[release-check macos-signed linux-package].all? { |j| jobs[j]["if"].to_s.include?("inputs.run_id == ''") })
sign = runs.("macos-signed")
bundle_commands = steps.("macos-signed").map { |step| step["run"].to_s }.select do |command|
  command.include?("--identifier-prefix app.brightterm.Bright") && command.include?("Contents/MacOS/bright")
end
%w[ram disk tokens].each do |app|
  path = "release-set/Bright.app/Contents/Helpers/#{app}"
  check.("#{app} is signed before the bundle and verified before and after stapling",
         bundle_commands.size == 3 && bundle_commands.all? { |cmd| cmd.include?(path) && cmd.rstrip.end_with?("release-set/Bright.app") })
end
check.("the signing job notarizes the app and the disk image", sign.scan("scripts/notarize-macos.sh").size == 2)
order = ["notarize-macos.sh release-set", "build-bright-dmg.sh", "sign-macos-binaries.sh --identifier-prefix app.brightterm.Bright \"$DMG\"", "notarize-macos.sh \"$DMG\""].map { |x| sign.index(x) }
check.("the disk image is built from the stapled app, then signed, then notarized",
       order.none?(&:nil?) && order == order.sort)
check.("no signing or notarizing step can be skipped or ignored",
       %w[macos-signed publish-preview publish-stable attach-release].all? do |j|
         steps.(j).none? { |s| s.key?("continue-on-error") || s["run"].to_s.include?("|| true") || s.key?("if") }
       end)
check.("the signing job has no unsigned fallback", !sign.include?("--adhoc"))
check.("the signing secrets come from repository secrets only",
       steps.("macos-signed").all? do |s|
         s.fetch("env", {}).select { |k, _| k.start_with?("APPLE_") }.values.all? { |v| v.to_s.start_with?("${{ secrets.") }
       end)
check.("no step expands a tag name or an input inside a script",
       %w[publish-preview publish-stable attach-release].all? do |j|
         steps.(j).none? { |s| s["run"].to_s.include?("github.ref_name") || s["run"].to_s.include?("inputs.") }
       end)
check.("every action in the jobs with write access is pinned to a full commit",
       %w[publish-preview publish-stable attach-release].all? do |j|
         steps.(j).all? { |s| !s.key?("uses") || s["uses"].split("@")[1].to_s.size == 40 }
       end)
exit(failed ? 1 : 0)
RUBY
