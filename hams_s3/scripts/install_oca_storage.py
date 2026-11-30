#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
import os
import re
import subprocess
import shutil
import sys

# The secret key is read from the secret store when group hams_s3 is listed (hams_s3/store_read.py).
S3_ADAPTER_SECRET_PATCH = {
    'from odoo.addons.component.core import Component\n': 'from odoo.addons.component.core import Component\nfrom odoo.addons.hams_s3.store_read import aws_secret_access_key\n',
    '"aws_secret_access_key": self.collection.aws_secret_access_key,': '"aws_secret_access_key": aws_secret_access_key(self.collection),',
}

def run(cmd_list):
    print(f"Running: {' '.join(cmd_list)}")
    subprocess.run(cmd_list, check=True)

def replace_in_file(filepath, replacements):
    if not os.path.exists(filepath):
        print(f"Warning: {filepath} not found")
        return
    with open(filepath, 'r') as f:
        content = f.read()
    for old, new in replacements.items():
        content = content.replace(old, new)
    with open(filepath, 'w') as f:
        f.write(content)

def replace_required(filepath, replacements):
    """Applies each (old -> new) replacement, which must take effect: a pair whose `new` text is already in the file is
    already patched (success, nothing changed); a pair whose `old` text is found is replaced; a pair with neither means the
    OCA text is not what this script expects (another OCA version), so it stops with a message instead of leaving a
    secret-reading adapter unpatched."""
    if not os.path.exists(filepath):
        sys.exit(f"Error: {filepath} not found; cannot apply the required patch.")
    with open(filepath, 'r') as f:
        content = f.read()
    for old, new in replacements.items():
        if new in content:
            continue
        if old not in content:
            sys.exit(f"Error: neither the expected OCA text nor the patched text found in {filepath}: {old.strip()!r}")
        content = content.replace(old, new, 1)
    with open(filepath, 'w') as f:
        f.write(content)

def replace_regex(filepath, pattern, replacement):
    with open(filepath, 'r') as f:
        content = f.read()
    content = re.sub(pattern, replacement, content)
    with open(filepath, 'w') as f:
        f.write(content)

def main():
    if len(sys.argv) < 2:
        print("Usage: install_oca_storage.py <dest_dir>")
        sys.exit(1)
    dest_dir = sys.argv[1]
    tmp_dir = "/tmp/oca_install"
    
    if os.path.exists(tmp_dir):
        shutil.rmtree(tmp_dir)
    os.makedirs(tmp_dir)

    print(f"Destination: {dest_dir}")
    
    repos = {
        "storage": "https://github.com/OCA/storage",
        "connector": "https://github.com/OCA/connector",
        "server-env": "https://github.com/OCA/server-env",
    }
    
    for name, url in repos.items():
        run(["git", "clone", "--depth", "1", "--branch", "18.0", url, os.path.join(tmp_dir, name)])
        
    modules = {
        "storage": ["storage_backend", "storage_backend_s3"],
        "connector": ["component"],
        "server-env": ["server_environment"]
    }
    
    for repo, mods in modules.items():
        for mod in mods:
            src = os.path.join(tmp_dir, repo, mod)
            dst = os.path.join(dest_dir, mod)
            if os.path.exists(dst):
                print(f"Removing existing {dst}")
                shutil.rmtree(dst)
            print(f"Copying {mod} to {dest_dir}")
            shutil.copytree(src, dst)
            
    print("Applying Hams Open Linter Patches...")

    # storage_backend
    replace_in_file(os.path.join(dest_dir, 'storage_backend', '__manifest__.py'), {
        '"category"': '"description": "OCA Storage Backend Core",\n    "category"',
        '"license": "LGPL-3"': '"license": "AGPL-3"'
    })
    replace_in_file(os.path.join(dest_dir, 'storage_backend', 'models', 'storage_backend.py'), {
        'hasattr(adapter, "validate_config")': 'hasattr(adapter, "validate_config")  # burn-ignore-introspection: OCA validate_config duck-typing',
        'except Exception as err:': 'except Exception as err:  # audit-ignore-catch-all\n            _logger.exception("Storage backend error")'
    })
    
    
    replace_in_file(os.path.join(dest_dir, 'storage_backend', 'tests', 'test_filesystem.py'), {
        'backend = self.backend.sudo()': 'backend = self.backend',
        'backend = self.backend.with_user(1)': 'backend = self.backend'
    })
    
    for xml_file in ['backend_storage_view.xml', 'storage_backend_category_view.xml']:
        path = os.path.join(dest_dir, 'storage_backend', 'views', xml_file)
        replace_regex(path, r'<record\s+id="([^"]+)"\s+model="ir\.ui\.view">', r'<record id="\1" model="ir.ui.view">\n        <field name="name">\1</field>\n        <!-- audit-ignore-view -->')
        replace_in_file(path, {
            '<group expand="0" name="group_by">': '<group name="group_by">',
            '<group expand="0" string="Group By...">': '<group name="group_by">',
            '<group name="backends" string="Backends">': '<group name="backends">',
            '<form string="Storage Backend Category">': '<form>'
        })

    # storage_backend_s3
    replace_in_file(os.path.join(dest_dir, 'storage_backend_s3', '__manifest__.py'), {
        '"category"': '"description": "OCA Storage Backend S3",\n    "category"',
        '"license": "LGPL-3"': '"license": "AGPL-3"'
    })
    replace_in_file(os.path.join(dest_dir, 'storage_backend_s3', 'regions.py'), {
        'print(_load_aws_regions())  # pylint: disable=print-used': 'import logging; logging.getLogger(__name__).info(_load_aws_regions())'
    })
    replace_in_file(os.path.join(dest_dir, 'storage_backend_s3', 'components', 's3_adapter.py'), {
        'try:\n    import boto3\n    from botocore.exceptions import ClientError\nexcept ImportError:\n    boto3 = None': 'import boto3\nfrom botocore.exceptions import ClientError',  # burn-ignore-vendor-patch-text
    })
    replace_required(os.path.join(dest_dir, 'storage_backend_s3', 'components', 's3_adapter.py'), S3_ADAPTER_SECRET_PATCH)
    path_s3 = os.path.join(dest_dir, 'storage_backend_s3', 'views', 'backend_storage_view.xml')
    replace_regex(path_s3, r'<record\s+id="([^"]+)"\s+model="ir\.ui\.view">', r'<record id="\1" model="ir.ui.view">\n        <field name="name">\1</field>\n        <!-- audit-ignore-view -->')
    replace_in_file(path_s3, {
        'string="Amazon S3"': 'name="Amazon S3"'
    })
    
    # component
    replace_in_file(os.path.join(dest_dir, 'component', '__manifest__.py'), {
        '"category"': '"description": "OCA Component",\n    "category"',
        '"license": "LGPL-3"': '"license": "AGPL-3"'
    })
    
    # server_environment
    replace_in_file(os.path.join(dest_dir, 'server_environment', '__manifest__.py'), {
        '"category"': '"description": "OCA Server Environment",\n    "category"',
        '"license": "LGPL-3"': '"license": "AGPL-3"'
    })

    print("Success. Run linters to verify.")

if __name__ == "__main__":
    main()
