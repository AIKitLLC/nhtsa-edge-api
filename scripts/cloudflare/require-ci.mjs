const workflow = process.argv[2];
const ref = `/.github/workflows/${workflow}@refs/heads/main`;

if (process.env.GITHUB_ACTIONS !== "true" || !process.env.GITHUB_WORKFLOW_REF?.endsWith(ref)) {
  console.error(`Deployment blocked. Use GitHub Actions workflow ${workflow} on main.`);
  process.exit(1);
}
