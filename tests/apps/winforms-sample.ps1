# A Windows target for scripts/e2e-http.sh (batch 16): one window, a button
# "Press" that adds a label "pressed". WinForms exposes both through UIA.
#
# -Password (batch 26, scripts/e2e-record.ps1): two text boxes more, "display"
# and "password" (shown as dots), for typed text and a secret in a recording.
# -Title: the window title. Under Windows PowerShell 5.1 the process has no DPI
# support, so on a scaled screen this is the "window without DPI support" case.
param(
    [switch]$Password,
    [string]$Title = 'guiro-http-sample'
)
Add-Type -AssemblyName System.Windows.Forms
$form = New-Object System.Windows.Forms.Form
$form.Text = $Title
$form.Width = 320
$form.Height = 200
$button = New-Object System.Windows.Forms.Button
$button.Text = 'Press'
$button.Left = 20
$button.Top = 20
$button.Add_Click({
    $label = New-Object System.Windows.Forms.Label
    $label.Text = 'pressed'
    $label.Left = 20
    $label.Top = 70
    $form.Controls.Add($label)
})
$form.Controls.Add($button)
if ($Password) {
    $form.Height = 260
    foreach ($spec in @(@('display', 110, $false), @('password', 145, $true))) {
        $box = New-Object System.Windows.Forms.TextBox
        $box.AccessibleName = $spec[0]
        $box.Name = $spec[0]
        $box.Left = 20
        $box.Top = $spec[1]
        $box.Width = 240
        $box.UseSystemPasswordChar = $spec[2]
        $form.Controls.Add($box)
    }
}
[void]$form.ShowDialog()
