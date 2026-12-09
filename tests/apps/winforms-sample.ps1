# A Windows target for scripts/e2e-http.sh (batch 16): one window, a button
# "Press" that adds a label "pressed". WinForms exposes both through UIA.
Add-Type -AssemblyName System.Windows.Forms
$form = New-Object System.Windows.Forms.Form
$form.Text = 'hangui-http-sample'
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
[void]$form.ShowDialog()
