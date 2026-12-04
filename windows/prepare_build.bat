cargo build --release -F publish,demo,steam

rmdir builds\resources /S /Q

mkdir builds\resources

robocopy resources builds\resources /s /e
robocopy dependencies builds /s /e

copy D:\crossy_multi\windows\target\release\roadtoads.exe builds
