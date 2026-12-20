CREATE TABLE profiles (
    id INT IDENTITY(1,1) NOT NULL,
    user_id INT NOT NULL,
    display_name NVARCHAR(100),
    bio NVARCHAR(MAX),
    avatar_url NVARCHAR(500),
    CONSTRAINT pk_profiles PRIMARY KEY (id)
);
