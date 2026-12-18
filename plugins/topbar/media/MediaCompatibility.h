// Only authorizes the optional private Win10 controller, never the public
// GSMTC client. An unknown build still gets the public/compatibility routes.
#include <wincrypt.h>
#include <wintrust.h>
#include <softpub.h>
#include <mscat.h>
#include <winver.h>
namespace mediaCompat {
bool family(DWORD major,DWORD minor,DWORD build,WORD arch,BYTE product){
    return major==10&&!minor&&build>=19041&&build<=19045&&
           arch==PROCESSOR_ARCHITECTURE_AMD64&&product==VER_NT_WORKSTATION;
}
bool system(){
    using Query=LONG(WINAPI*)(OSVERSIONINFOW*);
    auto query=(Query)GetProcAddress(GetModuleHandleW(L"ntdll.dll"),"RtlGetVersion");
    OSVERSIONINFOEXW os={};os.dwOSVersionInfoSize=sizeof(os);
    SYSTEM_INFO cpu;GetNativeSystemInfo(&cpu);
    return query&&query((OSVERSIONINFOW*)&os)==0&&
        family(os.dwMajorVersion,os.dwMinorVersion,os.dwBuildNumber,cpu.wProcessorArchitecture,os.wProductType);
}
// All five releases share the 19041 component base. Servicing revisions
// legitimately differ between the view provider, the shell and NPSM.
bool version(DWORD majorMinor,DWORD buildRevision){
    return majorMinor==0x000a0000&&HIWORD(buildRevision)==19041;
}
int componentVersion(const WCHAR* path){
    DWORD unused=0;
    DWORD bytes=GetFileVersionInfoSizeExW(FILE_VER_GET_NEUTRAL,path,&unused);
    if(!bytes||bytes>1024*1024)return 100;
    auto buf=HeapAlloc(GetProcessHeap(),0,bytes);
    if(!buf)return 110;
    VS_FIXEDFILEINFO* info=nullptr;UINT n=0;
    int rc=!GetFileVersionInfoExW(FILE_VER_GET_NEUTRAL,path,0,bytes,buf)?120:
        !VerQueryValueW(buf,L"\\",(void**)&info,&n)||!info||n<sizeof(*info)?130:
        info->dwSignature!=VS_FFI_SIGNATURE||info->dwFileType!=VFT_DLL?140:
        !version(info->dwFileVersionMS,info->dwFileVersionLS)?80:0;
    HeapFree(GetProcessHeap(),0,buf);
    return rc;
}
// Win10 ships catalog-signed DLLs, not necessarily embedded signatures.
// Check the member binding AND the Microsoft chain. No UI, network or cache files.
bool microsoft(WINTRUST_DATA& trust){
    GUID action=WINTRUST_ACTION_GENERIC_VERIFY_V2;
    trust.cbStruct=sizeof(trust);trust.dwUIChoice=WTD_UI_NONE;
    trust.fdwRevocationChecks=WTD_REVOKE_NONE;
    trust.dwProvFlags=WTD_CACHE_ONLY_URL_RETRIEVAL|WTD_REVOCATION_CHECK_NONE|WTD_DISABLE_MD2_MD4;
    trust.dwStateAction=WTD_STATEACTION_VERIFY;
    bool valid=false;
    if(WinVerifyTrust((HWND)INVALID_HANDLE_VALUE,&action,&trust)==ERROR_SUCCESS&&trust.hWVTStateData){
        auto provider=WTHelperProvDataFromStateData(trust.hWVTStateData);
        auto signer=provider?WTHelperGetProvSignerFromChain(provider,0,FALSE,0):nullptr;
        CERT_CHAIN_POLICY_PARA policy={};policy.cbSize=sizeof(policy);
        CERT_CHAIN_POLICY_STATUS result={};result.cbSize=sizeof(result);
        valid=signer&&signer->pChainContext&&CertVerifyCertificateChainPolicy(
            CERT_CHAIN_POLICY_MICROSOFT_ROOT,signer->pChainContext,&policy,&result)&&!result.dwError;
    }
    trust.dwStateAction=WTD_STATEACTION_CLOSE;
    WinVerifyTrust((HWND)INVALID_HANDLE_VALUE,&action,&trust);
    return valid;
}
bool signedImage(HCATADMIN admin,HANDLE file,const WCHAR* path){
    BYTE digest[32];DWORD n=sizeof(digest);
    if(admin&&CryptCATAdminCalcHashFromFileHandle2(admin,file,&n,digest,0)&&n==sizeof(digest)){
        WCHAR tag[65];constexpr WCHAR hex[]=L"0123456789ABCDEF";
        for(DWORD i=0;i<n;i++){
            tag[2*i]=hex[digest[i]>>4];tag[2*i+1]=hex[digest[i]&15];
        }
        tag[64]=0;
        HCATINFO cat=nullptr;
        while((cat=CryptCATAdminEnumCatalogFromHash(admin,digest,n,0,&cat))){
            CATALOG_INFO entry={};entry.cbStruct=sizeof(entry);
            if(!CryptCATCatalogInfoFromContext(cat,&entry,0))continue;
            WINTRUST_CATALOG_INFO member={};member.cbStruct=sizeof(member);
            member.pcwszCatalogFilePath=entry.wszCatalogFile;
            member.pcwszMemberTag=tag;member.pcwszMemberFilePath=path;
            member.hMemberFile=file;member.hCatAdmin=admin;
            member.pbCalculatedFileHash=digest;member.cbCalculatedFileHash=n;
            WINTRUST_DATA trust={};trust.dwUnionChoice=WTD_CHOICE_CATALOG;trust.pCatalog=&member;
            if(microsoft(trust)){
                CryptCATAdminReleaseCatalogContext(admin,cat,0);
                return true;
            }
        }
    }
    WINTRUST_FILE_INFO image={};image.cbStruct=sizeof(image);
    image.pcwszFilePath=path;image.hFile=file;
    WINTRUST_DATA trust={};trust.dwUnionChoice=WTD_CHOICE_FILE;trust.pFile=&image;
    return microsoft(trust);
}
constexpr const WCHAR* names[]={L"Windows.ImmersiveShell.ServiceProvider.dll",L"twinui.pcshell.dll",
                               L"NPSM.dll",L"NPSMDesktopProvider.dll"};
// Keep the verified System32 files stable until the service has started.
struct Files {
    HANDLE handles[ARRAYSIZE(names)]={};
    void release(){
        for(auto& f:handles)if(f&&f!=INVALID_HANDLE_VALUE){CloseHandle(f);f=nullptr;}
    }
    ~Files(){release();}
    int check(){
        if(!system())return 60;
        WCHAR path[MAX_PATH];
        UINT base=GetSystemDirectoryW(path,ARRAYSIZE(path));
        if(!base||base>=MAX_PATH-64)return 61;
        path[base++]=L'\\';
        HCATADMIN admin=nullptr;
        CryptCATAdminAcquireContext2(&admin,nullptr,L"SHA256",nullptr,0);
        int rc=0;
        for(unsigned i=0;i<ARRAYSIZE(names);i++){
            lstrcpyW(path+base,names[i]);
            auto f=handles[i]=CreateFileW(path,GENERIC_READ,FILE_SHARE_READ,nullptr,OPEN_EXISTING,
                                          FILE_FLAG_OPEN_REPARSE_POINT,nullptr);
            BY_HANDLE_FILE_INFORMATION attr;
            if(f==INVALID_HANDLE_VALUE||!GetFileInformationByHandle(f,&attr)||
               (attr.dwFileAttributes&FILE_ATTRIBUTE_REPARSE_POINT)){rc=70+i;break;}
            if(int err=componentVersion(path)){rc=err+i;break;}
            if(!signedImage(admin,f,path)){rc=90+i;break;}
        }
        if(admin)CryptCATAdminReleaseContext(admin,0);
        return rc;
    }
};
bool policyTest(){
    constexpr auto cpu=PROCESSOR_ARCHITECTURE_AMD64;
    for(DWORD i=19041;i<=19045;i++)if(!family(10,0,i,cpu,VER_NT_WORKSTATION))return false;
    return !family(10,0,19040,cpu,1)&&!family(10,0,19046,cpu,1)&&!family(10,0,22000,cpu,1)&&
        !family(10,0,19045,PROCESSOR_ARCHITECTURE_ARM64,1)&&!family(10,0,19045,cpu,VER_NT_SERVER)&&
        version(0xa0000,MAKELONG(1,19041))&&version(0xa0000,MAKELONG(65535,19041))&&
        !version(0xa0000,MAKELONG(1,22621))&&!version(0xb0000,MAKELONG(1,19041));
}
}
